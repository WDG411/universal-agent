package com.agentreact.android.voice

import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.audio.NativeAudioEngine
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.voice.OnDeviceSentenceChunker
import com.agentreact.android.core.voice.OnDeviceSpeechProcessor
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.flow.updateAndGet
import kotlinx.coroutines.launch
import java.io.File
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.atomic.AtomicInteger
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
    CHECKING_BARGE_IN,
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
 * 显式不可变通话状态机内核：
 * 将原分散的 @Volatile wsConnected / isStreaming / isPlaying / AtomicInteger pendingPcmChunks
 * 统一收口为单一原子状态快照，杜绝跨线程竞态与视觉状态漂移。
 */
internal data class CallSessionFsm(
    val active: Boolean = false,
    val wsConnected: Boolean = false,
    val reconnecting: Boolean = false,
    val muted: Boolean = false,
    val isStreaming: Boolean = false,
    val pendingPcmChunks: Int = 0,
    val isPlayingEncoded: Boolean = false,
    val isRemoteWebRtcSpeaking: Boolean = false,
    val checkingBargeIn: Boolean = false,
    val userSpeaking: Boolean = false,
) {
    val isPlaying: Boolean
        get() = pendingPcmChunks > 0 || isPlayingEncoded || isRemoteWebRtcSpeaking

    val isAiActive: Boolean
        get() = isStreaming || isPlaying

    val canStreamUserPcm: Boolean
        get() = active && wsConnected && !reconnecting && !muted && !isAiActive

    fun deriveVisualState(): CallVisualState = when {
        !active -> CallVisualState.OFF
        muted -> CallVisualState.MUTED
        reconnecting -> CallVisualState.RECONNECTING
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
 * - 通过构造参数注入 [VoiceTransport]、[VoiceAudioPort]、[CallForegroundGuard]、[BargeInEvaluator]
 *   与可选的端侧离线语音处理器 [OnDeviceSpeechProcessor]；
 * - 将高频声波振幅拆分至独立 [amplitude] 流（50ms / 0.02 变化阈值节流），避免每秒 50 次重建 [VoiceCallUiState]；
 * - 通话建立时并发预热端侧 ASR / TTS 模型，消除首轮冷启动延迟；
 * - 开启端侧 ASR 时跳过 PCM 上行，本地转写后即时上屏字幕并发送 `text_turn`；
 * - 开启端侧 TTS 时协商 `client_tts=true`，在收到 `AssistantToken` 后本地断句流式合成并写入 PCM 播放通道；
 * - 支持通话中免断线热切换音色与知识库。
 */
class VoiceCallController(
    private val voiceTransport: VoiceTransport,
    private val audioPort: VoiceAudioPort,
    private val foregroundGuard: CallForegroundGuard,
    private val bargeInEvaluator: BargeInEvaluator,
    private val prefsProvider: () -> AppPreferences,
    private val ensureThreadId: suspend () -> String,
    dispatcher: CoroutineDispatcher = Dispatchers.Main.immediate,
    private val onDeviceProcessor: OnDeviceSpeechProcessor? = null,
    private val nowMsProvider: () -> Long = { System.currentTimeMillis() },
) {
    companion object {
        internal const val AMPLITUDE_THROTTLE_MS = 50L
        internal const val AMPLITUDE_CHANGE_THRESHOLD = 0.02f
        private val PCM_RATE_REGEX = Regex("rate=(\\d+)", RegexOption.IGNORE_CASE)
    }

    private val scope = CoroutineScope(SupervisorJob() + dispatcher)
    private val playbackQueue = ConcurrentLinkedQueue<Pair<ByteArray, String>>()
    private val sentenceChunker = OnDeviceSentenceChunker()
    private val ttsGeneration = AtomicInteger(0)
    private val playbackEpoch = AtomicLong(0L)
    private val captionIdSeq = AtomicLong(0L)
    private val lastAmplitudeEmitMs = AtomicLong(0L)

    private val fsm = MutableStateFlow(CallSessionFsm())
    private val _state = MutableStateFlow(VoiceCallUiState())
    val state: StateFlow<VoiceCallUiState> = _state.asStateFlow()

    private val _amplitude = MutableStateFlow(0f)
    val amplitude: StateFlow<Float> = _amplitude.asStateFlow()

    private var activeThreadId: String? = null
    private var wsConnectJob: Job? = null
    private var prewarmJob: Job? = null
    private var bargeInJob: Job? = null
    private var localAsrJob: Job? = null
    private var localTtsJob: Job? = null
    private var localTtsChannel: Channel<String>? = null
    private var currentAssistantText = StringBuilder()

    @Volatile
    private var activeLocalAsrDir: File? = null

    @Volatile
    private var activeLocalTtsDir: File? = null

    @Volatile
    private var captureStarted: Boolean = false

    @Volatile
    private var transportManagesNativeAudio: Boolean = false

    fun startCall(initialThreadId: String?) {
        if (fsm.value.active) return
        activeThreadId = initialThreadId
        playbackEpoch.incrementAndGet()
        playbackQueue.clear()
        currentAssistantText = StringBuilder()
        sentenceChunker.reset()

        val prefs = prefsProvider()
        val prefersNativeAudio = voiceTransport.prefersNativeAudio(prefs)
        val readiness = onDeviceProcessor?.resolveReadiness(prefs)
        // WebRTC 原生音轨模式由服务端执行 ASR 并由 LiveKit AudioSwitchHandler 独占音频路由，
        // 跳过 SenseVoiceSmall 预热并停用本地 AudioTrack 合成，避免内存浪费与路由冲突。
        activeLocalAsrDir = if (prefersNativeAudio) null else readiness?.asrDir
        activeLocalTtsDir = if (prefersNativeAudio) null else readiness?.ttsDir
        captureStarted = false
        transportManagesNativeAudio = prefersNativeAudio
        emitAmplitude(0f, force = true)
        fsm.value = CallSessionFsm(active = true)
        _state.value = VoiceCallUiState(
            active = true,
            visualState = CallVisualState.CONNECTING,
        )

        foregroundGuard.start()
        if (prefersNativeAudio) {
            voiceTransport.setAudioRoute(AudioRoute.SPEAKER)
        } else {
            audioPort.configureCommunicationAudio(AudioRoute.SPEAKER)
        }
        audioPort.setMuted(false)

        if (activeLocalTtsDir != null) {
            startLocalTtsWorker()
        }

        // 与 WebSocket 建连并行预热端侧 ASR / TTS 模型，消除首轮冷启动加载耗时
        if (onDeviceProcessor != null && (activeLocalAsrDir != null || activeLocalTtsDir != null)) {
            prewarmJob?.cancel()
            val asrDir = activeLocalAsrDir
            val ttsDir = activeLocalTtsDir
            prewarmJob = scope.launch {
                runCatching { onDeviceProcessor.prewarm(asrDir, ttsDir) }
            }
        }

        wsConnectJob?.cancel()
        wsConnectJob = scope.launch {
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
                prefs = prefsProvider(),
                onEvent = { event ->
                    scope.launch { handleTransportEvent(event) }
                },
            )
        }

        if (!prefersNativeAudio) {
            startLocalAudioCaptureIfNeeded()
        }
    }

    /**
     * 通话中免断线热更新音色、知识库与端侧推理策略：
     * 同步刷新端侧 ASR/TTS 目录与预热状态，并下发最新 `session_start` 给服务端，下一轮对话即时生效。
     */
    fun onPreferencesChanged(prefs: AppPreferences) {
        if (!fsm.value.active) return
        val readiness = onDeviceProcessor?.resolveReadiness(prefs)
        val newAsrDir = if (transportManagesNativeAudio) null else readiness?.asrDir
        val newTtsDir = if (transportManagesNativeAudio) null else readiness?.ttsDir
        val ttsChanged = newTtsDir?.absolutePath != activeLocalTtsDir?.absolutePath
        val asrChanged = newAsrDir?.absolutePath != activeLocalAsrDir?.absolutePath
        activeLocalAsrDir = newAsrDir
        activeLocalTtsDir = newTtsDir

        if (newTtsDir != null) {
            if (localTtsChannel == null) {
                startLocalTtsWorker()
            }
        } else {
            stopLocalTtsWorker()
        }

        if (onDeviceProcessor != null && ((asrChanged && newAsrDir != null) || (ttsChanged && newTtsDir != null))) {
            prewarmJob?.cancel()
            prewarmJob = scope.launch {
                runCatching {
                    onDeviceProcessor.prewarm(
                        asrDir = if (asrChanged) newAsrDir else null,
                        ttsDir = if (ttsChanged) newTtsDir else null,
                    )
                }
            }
        }

        voiceTransport.updateSessionConfig(prefs)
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

    private fun startLocalAudioCaptureIfNeeded() {
        if (captureStarted || transportManagesNativeAudio || !fsm.value.active) return
        captureStarted = true
        audioPort.startCapture(
            scope = scope,
            onAmplitude = { amp -> emitAmplitude(amp) },
            onSpeakingChanged = { speaking ->
                scope.launch {
                    if (!fsm.value.active) return@launch
                    val snapshot = updateFsm { it.copy(userSpeaking = speaking) }
                    if (snapshot.isAiActive && !snapshot.muted) {
                        audioPort.setPlaybackVolume(if (speaking) 0.35f else 1.0f)
                    }
                }
            },
            onPcmFrame = { pcm ->
                // 启用端侧 SenseVoice ASR 时无需上传实时 PCM 音频流，省带宽且零服务端 ASR 算力
                if (fsm.value.canStreamUserPcm && activeLocalAsrDir == null) {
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
        voiceTransport.setMuted(nextMuted)
        if (nextMuted) {
            audioPort.setPlaybackVolume(1.0f)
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
        if (transportManagesNativeAudio) {
            voiceTransport.setAudioRoute(next)
        } else {
            audioPort.configureCommunicationAudio(next)
        }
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
        prewarmJob?.cancel()
        prewarmJob = null
        bargeInJob?.cancel()
        bargeInJob = null
        localAsrJob?.cancel()
        localAsrJob = null
        stopLocalTtsWorker()
        activeLocalAsrDir = null
        activeLocalTtsDir = null
        scope.coroutineContext.cancelChildren()
        cancelCurrentTurnAndAudio()
        voiceTransport.close()
        audioPort.release()
        foregroundGuard.stop()
        emitAmplitude(0f, force = true)
        fsm.value = CallSessionFsm(active = false)
        _state.value = VoiceCallUiState(active = false, visualState = CallVisualState.OFF)
    }

    private fun startLocalTtsWorker() {
        stopLocalTtsWorker()
        val generation = ttsGeneration.incrementAndGet()
        val channel = Channel<String>(Channel.UNLIMITED)
        localTtsChannel = channel
        localTtsJob = scope.launch {
            val processor = onDeviceProcessor ?: return@launch
            for (clause in channel) {
                if (!fsm.value.active || ttsGeneration.get() != generation) break
                val ttsDir = activeLocalTtsDir ?: break
                val speed = prefsProvider().speechSpeed
                runCatching {
                    processor.synthesizeClauseStreaming(
                        ttsDir = ttsDir,
                        text = clause,
                        speed = speed,
                        isActive = { fsm.value.active && ttsGeneration.get() == generation },
                    ) { pcm ->
                        if (!fsm.value.active || ttsGeneration.get() != generation || pcm.pcm16Bytes.isEmpty()) {
                            return@synthesizeClauseStreaming
                        }
                        val chunkEpoch = playbackEpoch.get()
                        updateFsm { it.copy(pendingPcmChunks = it.pendingPcmChunks + 1, userSpeaking = false) }
                        audioPort.writePcmChunk(pcm.pcm16Bytes, pcm.sampleRate) {
                            scope.launch {
                                if (!fsm.value.active || playbackEpoch.get() != chunkEpoch) return@launch
                                updateFsm { cur ->
                                    cur.copy(
                                        pendingPcmChunks = (cur.pendingPcmChunks - 1).coerceAtLeast(0),
                                        userSpeaking = false,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    private fun stopLocalTtsWorker() {
        ttsGeneration.incrementAndGet()
        localTtsJob?.cancel()
        localTtsJob = null
        localTtsChannel?.close()
        localTtsChannel = null
        sentenceChunker.reset()
    }

    private suspend fun handleUtterance(wavBytes: ByteArray, durationSec: Float, rms: Float) {
        val snapshot = fsm.value
        if (!snapshot.active || snapshot.muted || !snapshot.wsConnected || snapshot.reconnecting) return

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

        val asrDir = activeLocalAsrDir
        val processor = onDeviceProcessor
        if (asrDir != null && processor != null) {
            localAsrJob?.cancel()
            localAsrJob = scope.launch {
                updateFsm { it.copy(isStreaming = true, userSpeaking = false) }
                val transcript = runCatching {
                    processor.transcribeWav(asrDir, wavBytes)
                }.getOrNull()?.trim()
                if (!fsm.value.active) return@launch
                if (!transcript.isNullOrBlank()) {
                    appendCaption(CaptionRole.USER, transcript)
                    startWsTurn { voiceTransport.sendTextTurn(transcript) }
                } else {
                    updateFsm { it.copy(isStreaming = false, userSpeaking = false) }
                }
            }
            return
        }

        startWsTurn { voiceTransport.commitSpeech() }
    }

    private fun startWsTurn(trigger: () -> Unit) {
        currentAssistantText = StringBuilder()
        sentenceChunker.reset()
        if (activeLocalTtsDir != null && localTtsChannel == null) {
            startLocalTtsWorker()
        }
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
        val match = PCM_RATE_REGEX.find(mediaType)
        return match?.groupValues?.getOrNull(1)?.toIntOrNull()?.coerceIn(8_000, 48_000)
            ?: NativeAudioEngine.DEFAULT_PCM_PLAYBACK_RATE
    }

    private fun handleTransportEvent(event: VoiceTransportEvent) {
        if (!fsm.value.active) return
        when (event) {
            is VoiceTransportEvent.Connected -> {
                updateFsm { it.copy(wsConnected = true, reconnecting = false, userSpeaking = false) }
                _state.update { it.copy(error = null) }
            }
            is VoiceTransportEvent.Reconnecting -> {
                emitAmplitude(0f, force = true)
                if (transportManagesNativeAudio) {
                    voiceTransport.setRemoteAudioVolume(1.0f)
                }
                updateFsm { it.copy(reconnecting = true, isRemoteWebRtcSpeaking = false, userSpeaking = false) }
            }
            is VoiceTransportEvent.Reconnected -> {
                updateFsm { it.copy(reconnecting = false, wsConnected = true) }
                _state.update { it.copy(error = null) }
            }
            is VoiceTransportEvent.ConnectionQualityChanged -> {
                _state.update { it.copy(connectionQuality = event.quality) }
            }
            is VoiceTransportEvent.Transcript -> {
                currentAssistantText = StringBuilder()
                sentenceChunker.reset()
                if (activeLocalTtsDir != null && localTtsChannel == null) {
                    startLocalTtsWorker()
                }
                updateFsm { it.copy(isStreaming = true, userSpeaking = false, checkingBargeIn = false) }
                appendCaption(CaptionRole.USER, event.text)
            }
            is VoiceTransportEvent.AssistantToken -> {
                currentAssistantText.append(event.delta)
                upsertLatestAssistantCaption(currentAssistantText.toString())
                if (activeLocalTtsDir != null) {
                    sentenceChunker.feed(event.delta).forEach { clause ->
                        localTtsChannel?.trySend(clause)
                    }
                }
            }
            is VoiceTransportEvent.AudioChunk -> {
                if (event.mediaType.startsWith("audio/pcm", ignoreCase = true)) {
                    val sampleRate = parsePcmSampleRate(event.mediaType)
                    val chunkEpoch = playbackEpoch.get()
                    updateFsm { it.copy(pendingPcmChunks = it.pendingPcmChunks + 1, userSpeaking = false) }
                    audioPort.writePcmChunk(event.bytes, sampleRate) {
                        scope.launch {
                            if (!fsm.value.active || playbackEpoch.get() != chunkEpoch) return@launch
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
                playbackEpoch.incrementAndGet()
                if (activeLocalTtsDir != null) {
                    startLocalTtsWorker()
                }
                playbackQueue.clear()
                audioPort.stopPlayback()
                voiceTransport.setRemoteAudioVolume(1.0f)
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
                if (activeLocalTtsDir != null) {
                    sentenceChunker.flush().forEach { clause ->
                        localTtsChannel?.trySend(clause)
                    }
                }
                voiceTransport.setRemoteAudioVolume(1.0f)
                updateFsm { it.copy(isStreaming = false, isRemoteWebRtcSpeaking = false, userSpeaking = false) }
            }
            is VoiceTransportEvent.TransportModeChanged -> {
                transportManagesNativeAudio = event.managesNativeAudio
                _state.update { it.copy(transportLabel = event.label) }
                if (event.managesNativeAudio) {
                    activeLocalAsrDir = null
                    activeLocalTtsDir = null
                    stopLocalTtsWorker()
                    if (captureStarted) {
                        captureStarted = false
                        audioPort.stopCapture()
                    }
                    voiceTransport.setAudioRoute(_state.value.audioRoute)
                } else {
                    val readiness = onDeviceProcessor?.resolveReadiness(prefsProvider())
                    activeLocalAsrDir = readiness?.asrDir
                    activeLocalTtsDir = readiness?.ttsDir
                    if (activeLocalTtsDir != null && localTtsChannel == null) {
                        startLocalTtsWorker()
                    }
                    if (onDeviceProcessor != null && (activeLocalAsrDir != null || activeLocalTtsDir != null)) {
                        prewarmJob?.cancel()
                        val asrDir = activeLocalAsrDir
                        val ttsDir = activeLocalTtsDir
                        prewarmJob = scope.launch {
                            runCatching { onDeviceProcessor.prewarm(asrDir, ttsDir) }
                        }
                    }
                    audioPort.configureCommunicationAudio(_state.value.audioRoute)
                    startLocalAudioCaptureIfNeeded()
                }
            }
            is VoiceTransportEvent.LocalAudioState -> {
                emitAmplitude(event.amplitude, force = true)
                val snapshot = updateFsm { it.copy(userSpeaking = event.speaking) }
                if (transportManagesNativeAudio && snapshot.isAiActive && !snapshot.muted) {
                    voiceTransport.setRemoteAudioVolume(if (event.speaking) 0.2f else 1.0f)
                }
            }
            is VoiceTransportEvent.RemoteSpeakingChanged -> {
                val snapshot = updateFsm { it.copy(isRemoteWebRtcSpeaking = event.speaking) }
                if (transportManagesNativeAudio && !event.speaking && !snapshot.isAiActive) {
                    voiceTransport.setRemoteAudioVolume(1.0f)
                }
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
        playbackEpoch.incrementAndGet()
        voiceTransport.sendInterrupt()
        voiceTransport.setRemoteAudioVolume(1.0f)
        if (activeLocalTtsDir != null) {
            startLocalTtsWorker()
        }
        playbackQueue.clear()
        audioPort.stopPlayback()
        audioPort.setPlaybackVolume(1.0f)
        updateFsm {
            it.copy(
                isStreaming = false,
                pendingPcmChunks = 0,
                isPlayingEncoded = false,
                isRemoteWebRtcSpeaking = false,
                checkingBargeIn = false,
                userSpeaking = false,
            )
        }
    }

    private fun appendCaption(role: CaptionRole, text: String) {
        val trimmed = text.trim()
        if (trimmed.isEmpty()) return
        _state.update { state ->
            val last = state.captions.lastOrNull()
            if (last != null && last.role == role && last.text == trimmed) {
                state
            } else {
                val entry = CaptionEntry(role = role, text = trimmed, id = captionIdSeq.incrementAndGet())
                state.copy(captions = (state.captions + entry).takeLast(24))
            }
        }
    }

    private fun upsertLatestAssistantCaption(fullText: String) {
        _state.update { state ->
            val list = state.captions.toMutableList()
            if (list.isNotEmpty() && list.last().role == CaptionRole.ASSISTANT) {
                val existing = list.last()
                list[list.lastIndex] = existing.copy(text = fullText)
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
