package com.agentreact.android.voice

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.VoiceAsrMode
import com.agentreact.android.core.voice.OnDeviceSpeechProcessor
import com.agentreact.android.core.voice.OnDeviceStreamingAsrSession
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch
import java.io.File

/**
 * 客户端 ASR 策略统一输出事件。
 */
sealed interface VoiceAsrEvent {
    data class SpeakingChanged(val speaking: Boolean, val amplitude: Float) : VoiceAsrEvent
    data object BargeIn : VoiceAsrEvent
    data class PartialTranscript(val text: String) : VoiceAsrEvent
    data class FinalTranscript(val text: String) : VoiceAsrEvent
}

/**
 * 语音识别策略接口（Strategy Pattern，建连时按设置静态实例化一次，不做通话中热切换）：
 * - [ServerStreamingAsrStrategy]：服务端双通道 ASR（LiveKit 上行音轨 → 服务端实时字幕 + SenseVoiceSmall）
 * - [OnDeviceZipformerAsrStrategy]：端侧流式 Zipformer（3A 净化 PCM → 本地实时字幕 → `text_turn`）
 * - [OnDeviceSenseVoiceAsrStrategy]：端侧高精度 SenseVoiceSmall（3A 净化 PCM → 本地识别 → `text_turn`）
 */
interface VoiceAsrStrategy {
    val usesClientAsr: Boolean
    val modeLabel: String
    val fallbackNotice: String? get() = null

    fun start(scope: CoroutineScope, onEvent: (VoiceAsrEvent) -> Unit) {}
    fun onCapturedAudio(samples: FloatArray, sampleRate: Int, rmsAmplitude: Float, aiActive: Boolean) {}
    fun onInterrupt() {}
    fun stop() {}
}

/**
 * 策略工厂：在每次 `startCall()` 时按当前 [AppPreferences.voiceAsrMode] 静态创建唯一策略实例。
 * 若用户选中了端侧模型但本地未下载或原生 AAR 未链接，显式回退为服务端流式并附带提示文案。
 */
class VoiceAsrStrategyFactory(
    private val onDeviceProcessor: OnDeviceSpeechProcessor?,
) {
    fun create(prefs: AppPreferences): VoiceAsrStrategy {
        return when (prefs.voiceAsrMode) {
            VoiceAsrMode.SERVER_STREAMING -> ServerStreamingAsrStrategy()
            VoiceAsrMode.ON_DEVICE_ZIPFORMER -> {
                val readiness = onDeviceProcessor?.resolveReadiness()
                val dir = readiness?.zipformerDir
                if (onDeviceProcessor != null && readiness?.zipformerReady == true && dir != null) {
                    OnDeviceZipformerAsrStrategy(onDeviceProcessor, dir)
                } else {
                    ServerStreamingAsrStrategy(
                        fallbackNotice = "端侧流式 Zipformer 未下载，本次通话已改用服务端 SenseVoiceSmall 识别",
                    )
                }
            }
            VoiceAsrMode.ON_DEVICE_SENSEVOICE -> {
                val readiness = onDeviceProcessor?.resolveReadiness()
                val dir = readiness?.senseVoiceDir
                if (onDeviceProcessor != null && readiness?.senseVoiceReady == true && dir != null) {
                    OnDeviceSenseVoiceAsrStrategy(onDeviceProcessor, dir)
                } else {
                    ServerStreamingAsrStrategy(
                        fallbackNotice = "端侧 SenseVoiceSmall 未下载，本次通话已改用服务端 SenseVoiceSmall 识别",
                    )
                }
            }
        }
    }
}

/**
 * 服务端流式 ASR 策略：音频直接走 LiveKit 上行音轨由服务端解码，端侧不做重复 VAD/识别。
 */
class ServerStreamingAsrStrategy(
    override val fallbackNotice: String? = null,
) : VoiceAsrStrategy {
    override val usesClientAsr: Boolean = false
    override val modeLabel: String = "WebRTC · 双通道 (实时字幕 + SenseVoice)"
}

/**
 * 供端侧 ASR 策略共用的轻量能量 VAD（200ms 预滚、420ms 静默判停、AI 播报期抬高打断阈值）。
 * 当 [retainUtteranceSamples] 为 `false`（如流式 Zipformer）时，不再缓存整句 PCM 分片，避免句尾拼接数 MB 数组。
 */
internal class LocalEnergyVad(
    private val speechThreshold: Float = 0.09f,
    private val bargeInThreshold: Float = 0.25f,
    private val bargeInMinMs: Float = 260f,
    private val minSpeechMs: Float = 200f,
    private val silenceEndMs: Float = 420f,
    private val preRollMs: Float = 200f,
    private val maxUtteranceMs: Float = 15_000f,
    private val retainUtteranceSamples: Boolean = true,
) {
    data class StepResult(
        val speechStarted: Boolean = false,
        val bargeIn: Boolean = false,
        val preRollSamples: FloatArray? = null,
        val speechEnded: Boolean = false,
        val hasValidUtterance: Boolean = false,
        val utteranceSamples: FloatArray? = null,
        val inSpeech: Boolean = false,
    )

    private val preRollQueue = ArrayDeque<FloatArray>()
    private var preRollDurationMs = 0f

    private val speechChunks = ArrayList<FloatArray>()
    private var speechDurationMs = 0f
    private var silenceDurationMs = 0f
    private var bargeInAccumMs = 0f
    private var speaking = false

    fun reset() {
        preRollQueue.clear()
        preRollDurationMs = 0f
        speechChunks.clear()
        speechDurationMs = 0f
        silenceDurationMs = 0f
        bargeInAccumMs = 0f
        speaking = false
    }

    fun feed(samples: FloatArray, sampleRate: Int, rmsAmplitude: Float, aiActive: Boolean): StepResult {
        if (samples.isEmpty() || sampleRate <= 0) return StepResult(inSpeech = speaking)
        val frameMs = samples.size * 1000f / sampleRate
        if (!speaking) {
            preRollQueue.addLast(samples)
            preRollDurationMs += frameMs
            while (preRollDurationMs > preRollMs && preRollQueue.size > 1) {
                val dropped = preRollQueue.removeFirst()
                preRollDurationMs -= dropped.size * 1000f / sampleRate
            }
            if (aiActive) {
                if (rmsAmplitude >= bargeInThreshold) {
                    bargeInAccumMs += frameMs
                    if (bargeInAccumMs < bargeInMinMs) {
                        return StepResult(inSpeech = false)
                    }
                } else {
                    bargeInAccumMs = 0f
                    return StepResult(inSpeech = false)
                }
            } else {
                bargeInAccumMs = 0f
                if (rmsAmplitude < speechThreshold) {
                    return StepResult(inSpeech = false)
                }
            }
            speaking = true
            silenceDurationMs = 0f
            bargeInAccumMs = 0f
            val preRollMerged = concatChunks(preRollQueue)
            preRollQueue.clear()
            preRollDurationMs = 0f
            speechChunks.clear()
            if (retainUtteranceSamples) {
                speechChunks.add(preRollMerged)
            }
            speechDurationMs = preRollMerged.size * 1000f / sampleRate
            return StepResult(
                speechStarted = true,
                bargeIn = aiActive,
                preRollSamples = preRollMerged,
                inSpeech = true,
            )
        }
        val isSpeechFrame = rmsAmplitude >= speechThreshold

        if (retainUtteranceSamples) {
            speechChunks.add(samples)
        }
        speechDurationMs += frameMs
        if (isSpeechFrame) {
            silenceDurationMs = 0f
        } else {
            silenceDurationMs += frameMs
        }

        val shouldEnd = silenceDurationMs >= silenceEndMs || speechDurationMs >= maxUtteranceMs
        if (!shouldEnd) {
            return StepResult(inSpeech = true)
        }

        val isValid = (speechDurationMs - silenceDurationMs) >= minSpeechMs
        val validUtterance = if (isValid && retainUtteranceSamples) {
            concatChunks(speechChunks)
        } else {
            null
        }
        speechChunks.clear()
        speechDurationMs = 0f
        silenceDurationMs = 0f
        speaking = false
        return StepResult(
            speechEnded = true,
            hasValidUtterance = isValid,
            utteranceSamples = validUtterance,
            inSpeech = false,
        )
    }

    private fun concatChunks(chunks: Collection<FloatArray>): FloatArray {
        val total = chunks.sumOf { it.size }
        val out = FloatArray(total)
        var offset = 0
        for (chunk in chunks) {
            chunk.copyInto(out, offset)
            offset += chunk.size
        }
        return out
    }
}

internal sealed interface AsrWorkerCommand {
    data class AudioFrame(
        val samples: FloatArray,
        val sampleRate: Int,
        val rmsAmplitude: Float,
        val aiActive: Boolean,
    ) : AsrWorkerCommand

    data object Interrupt : AsrWorkerCommand
}

/**
 * 端侧 ASR 策略抽象基类（Template Method）：
 * - 通过单一后台消费者 `workerJob` 串行处理全部音频帧与 `Interrupt` 控制事件，彻底消除 `vad.reset()` 与 JNI `session.reset()` 的并发竞态及主线程阻塞；
 * - 子类只需实现 [prepareWorker]、[onVadStep]、[onWorkerInterrupt] 与 [onWorkerCleanup]。
 */
abstract class BaseOnDeviceAsrStrategy internal constructor(
    retainUtteranceSamples: Boolean,
) : VoiceAsrStrategy {
    final override val usesClientAsr: Boolean = true

    private val vad = LocalEnergyVad(retainUtteranceSamples = retainUtteranceSamples)
    private var commandChannel: Channel<AsrWorkerCommand>? = null
    private var workerJob: Job? = null

    final override fun start(scope: CoroutineScope, onEvent: (VoiceAsrEvent) -> Unit) {
        stop()
        val channel = Channel<AsrWorkerCommand>(
            capacity = 256,
            onBufferOverflow = BufferOverflow.DROP_OLDEST,
        )
        commandChannel = channel
        workerJob = scope.launch(Dispatchers.Default) {
            vad.reset()
            if (!prepareWorker()) return@launch
            try {
                for (command in channel) {
                    when (command) {
                        AsrWorkerCommand.Interrupt -> {
                            vad.reset()
                            onWorkerInterrupt()
                        }
                        is AsrWorkerCommand.AudioFrame -> {
                            val step = vad.feed(
                                samples = command.samples,
                                sampleRate = command.sampleRate,
                                rmsAmplitude = command.rmsAmplitude,
                                aiActive = command.aiActive,
                            )
                            onVadStep(command, step, onEvent)
                        }
                    }
                }
            } finally {
                onWorkerCleanup()
                vad.reset()
            }
        }
    }

    final override fun onCapturedAudio(samples: FloatArray, sampleRate: Int, rmsAmplitude: Float, aiActive: Boolean) {
        commandChannel?.trySend(AsrWorkerCommand.AudioFrame(samples, sampleRate, rmsAmplitude, aiActive))
    }

    final override fun onInterrupt() {
        commandChannel?.trySend(AsrWorkerCommand.Interrupt)
    }

    final override fun stop() {
        commandChannel?.close()
        commandChannel = null
        workerJob?.cancel()
        workerJob = null
    }

    protected open suspend fun prepareWorker(): Boolean = true

    internal abstract suspend fun onVadStep(
        frame: AsrWorkerCommand.AudioFrame,
        step: LocalEnergyVad.StepResult,
        onEvent: (VoiceAsrEvent) -> Unit,
    )

    protected open suspend fun onWorkerInterrupt() {}

    protected open suspend fun onWorkerCleanup() {}
}

/**
 * 端侧流式 Zipformer 策略：
 * 直接接收 LiveKit `LocalAudioTrack.addSink` 的 3A 净化 PCM，后台单消费者实时送入 `OnlineRecognizer` 边说边出字，
 * 静默 420ms 后立刻提交最终文本。
 */
class OnDeviceZipformerAsrStrategy(
    private val processor: OnDeviceSpeechProcessor,
    private val modelDir: File,
) : BaseOnDeviceAsrStrategy(retainUtteranceSamples = false) {
    override val modeLabel: String = "WebRTC · 端侧流式"

    private var session: OnDeviceStreamingAsrSession? = null
    private var lastPartial: String = ""

    override suspend fun prepareWorker(): Boolean {
        lastPartial = ""
        val activeSession = processor.openZipformerSession(modelDir) ?: return false
        session = activeSession
        return true
    }

    override suspend fun onVadStep(
        frame: AsrWorkerCommand.AudioFrame,
        step: LocalEnergyVad.StepResult,
        onEvent: (VoiceAsrEvent) -> Unit,
    ) {
        val activeSession = session ?: return
        if (step.speechStarted) {
            if (step.bargeIn) {
                onEvent(VoiceAsrEvent.BargeIn)
            }
            onEvent(VoiceAsrEvent.SpeakingChanged(true, frame.rmsAmplitude))
            activeSession.reset()
            lastPartial = ""
            val pre = step.preRollSamples
            if (pre != null && pre.isNotEmpty()) {
                val partial = activeSession.acceptPcm(pre, frame.sampleRate)
                if (partial.isNotBlank() && partial != lastPartial) {
                    lastPartial = partial
                    onEvent(VoiceAsrEvent.PartialTranscript(partial))
                }
            }
        } else if (step.inSpeech) {
            val partial = activeSession.acceptPcm(frame.samples, frame.sampleRate)
            if (partial.isNotBlank() && partial != lastPartial) {
                lastPartial = partial
                onEvent(VoiceAsrEvent.PartialTranscript(partial))
            }
        }

        if (step.speechEnded) {
            onEvent(VoiceAsrEvent.SpeakingChanged(false, 0f))
            if (step.hasValidUtterance) {
                val finalText = activeSession.finish().ifBlank { lastPartial }.trim()
                lastPartial = ""
                if (finalText.isNotBlank()) {
                    onEvent(VoiceAsrEvent.FinalTranscript(finalText))
                }
            } else {
                activeSession.reset()
                lastPartial = ""
            }
        }
    }

    override suspend fun onWorkerInterrupt() {
        lastPartial = ""
        session?.reset()
    }

    override suspend fun onWorkerCleanup() {
        lastPartial = ""
        session?.release()
        session = null
    }
}

/**
 * 端侧高精度 SenseVoiceSmall 策略：
 * 接收 LiveKit `LocalAudioTrack.addSink` 的 3A 净化 PCM，端侧 VAD 切句后调用本地 `OfflineRecognizer` 识别并发送 `text_turn`。
 */
class OnDeviceSenseVoiceAsrStrategy(
    private val processor: OnDeviceSpeechProcessor,
    private val modelDir: File,
) : BaseOnDeviceAsrStrategy(retainUtteranceSamples = true) {
    override val modeLabel: String = "WebRTC · 端侧高精度"

    override suspend fun prepareWorker(): Boolean {
        runCatching { processor.prewarmSenseVoice(modelDir) }
        return true
    }

    override suspend fun onVadStep(
        frame: AsrWorkerCommand.AudioFrame,
        step: LocalEnergyVad.StepResult,
        onEvent: (VoiceAsrEvent) -> Unit,
    ) {
        if (step.speechStarted) {
            if (step.bargeIn) {
                onEvent(VoiceAsrEvent.BargeIn)
            }
            onEvent(VoiceAsrEvent.SpeakingChanged(true, frame.rmsAmplitude))
        }
        if (step.speechEnded) {
            onEvent(VoiceAsrEvent.SpeakingChanged(false, 0f))
            val utterance = step.utteranceSamples
            if (utterance != null && utterance.isNotEmpty()) {
                val text = runCatching {
                    processor.transcribeSenseVoicePcm(modelDir, utterance, frame.sampleRate)
                }.getOrNull()?.trim()
                if (!text.isNullOrBlank()) {
                    onEvent(VoiceAsrEvent.FinalTranscript(text))
                }
            }
        }
    }
}
