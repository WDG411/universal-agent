package com.agentreact.android.core.audio

import java.util.concurrent.atomic.AtomicLong
import kotlin.math.max
import kotlin.math.roundToInt

/**
 * 本地音频播放状态：
 * - [STOPPED]：空闲/已中止；
 * - [PLAYING]：正常推流播放；
 * - [SOFT_PAUSED]：柔和打断暂停态（已完成或正在执行 30ms 淡出，缓冲队列保持不动）。
 */
enum class PlaybackState {
    STOPPED,
    PLAYING,
    SOFT_PAUSED,
}

/**
 * 带播放代际（epoch）标记的 PCM16 单声道音频帧。
 */
data class PcmAudioFrame(
    val epoch: Long,
    val samples: ShortArray,
) {
    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is PcmAudioFrame) return false
        return epoch == other.epoch && samples.contentEquals(other.samples)
    }

    override fun hashCode(): Int {
        var result = epoch.hashCode()
        result = 31 * result + samples.contentHashCode()
        return result
    }
}

/**
 * 端侧双阶段柔和打断（Soft Barge-in）音频播放引擎：
 * - 收到 `soft_pause` 时执行默认 30ms 本地播放音量平滑淡出，暂停推流但保留 PCM 缓冲队列与当前代际；
 * - 收到 `resume_playback` 时平滑淡入恢复播放，无缝续播队列中剩余音频；
 * - 收到 `hard_cancel` 时立即清空 PCM 队列、原子递增 [playbackEpoch] 并中止当前播放轮次。
 */
class NativeAudioEngine(
    initialSampleRateHz: Int = DEFAULT_OUTPUT_SAMPLE_RATE,
    private val onGainChanged: ((Float) -> Unit)? = null,
) {
    companion object {
        const val DEFAULT_OUTPUT_SAMPLE_RATE = 24_000
        const val DEFAULT_FADE_DURATION_MS = 30
    }

    private val lock = Any()
    private val epochCounter = AtomicLong(0L)
    private val pcmQueue = ArrayDeque<PcmAudioFrame>()

    private var sampleRateHz: Int = initialSampleRateHz.coerceAtLeast(8_000)
    private var state: PlaybackState = PlaybackState.STOPPED
    private var gain: Float = 1.0f

    private var fadeActive: Boolean = false
    private var fadeStartGain: Float = 1.0f
    private var fadeTargetGain: Float = 1.0f
    private var fadeTotalSamples: Int = 0
    private var fadeElapsedSamples: Int = 0

    val playbackEpoch: Long
        get() = epochCounter.get()

    fun configure(outputSampleRateHz: Int) {
        if (outputSampleRateHz <= 0) return
        synchronized(lock) {
            sampleRateHz = outputSampleRateHz.coerceAtLeast(8_000)
        }
    }

    fun currentSampleRateHz(): Int = synchronized(lock) { sampleRateHz }

    fun currentState(): PlaybackState = synchronized(lock) { state }

    fun currentGain(): Float = synchronized(lock) { gain }

    fun queuedFrameCount(): Int = synchronized(lock) { pcmQueue.size }

    fun queuedSampleCount(): Int = synchronized(lock) {
        var total = 0
        for (frame in pcmQueue) {
            total += frame.samples.size
        }
        total
    }

    fun fadeSamplesForMs(durationMs: Int): Int {
        val sr = synchronized(lock) { sampleRateHz }
        val clampedMs = durationMs.coerceAtLeast(1)
        return max(1, (sr.toLong() * clampedMs / 1000L).toInt())
    }

    /**
     * 入队一帧 PCM16 音频。若代际 [epoch] 与当前 [playbackEpoch] 不一致则直接丢弃。
     */
    fun enqueuePcm(samples: ShortArray, epoch: Long = playbackEpoch): Boolean {
        if (samples.isEmpty()) return false
        synchronized(lock) {
            if (epoch != epochCounter.get()) return false
            pcmQueue.addLast(PcmAudioFrame(epoch = epoch, samples = samples.copyOf()))
            if (state == PlaybackState.STOPPED) {
                state = PlaybackState.PLAYING
            }
            return true
        }
    }

    /**
     * 第一阶段柔和打断：启动 [fadeOutMs]（默认 30ms）平滑音量淡出并暂停推流，不清空 PCM 缓冲队列，不递增 epoch。
     */
    fun softPause(fadeOutMs: Int = DEFAULT_FADE_DURATION_MS) {
        val notifyGain: Float
        synchronized(lock) {
            state = PlaybackState.SOFT_PAUSED
            val rampSamples = fadeSamplesForMsLocked(fadeOutMs)
            fadeActive = true
            fadeStartGain = gain
            fadeTargetGain = 0f
            fadeTotalSamples = rampSamples
            fadeElapsedSamples = 0
            notifyGain = gain
        }
        onGainChanged?.invoke(notifyGain)
    }

    /**
     * 柔和打断回退恢复：从当前增益平滑淡入至 1.0，继续消费保留在缓冲队列中的 PCM 音频。
     */
    fun resumePlayback(fadeInMs: Int = DEFAULT_FADE_DURATION_MS) {
        val notifyGain: Float
        synchronized(lock) {
            state = PlaybackState.PLAYING
            val rampSamples = fadeSamplesForMsLocked(fadeInMs)
            fadeActive = true
            fadeStartGain = gain
            fadeTargetGain = 1.0f
            fadeTotalSamples = rampSamples
            fadeElapsedSamples = 0
            notifyGain = gain
        }
        onGainChanged?.invoke(notifyGain)
    }

    /**
     * 第二阶段硬打断：立即清空 PCM 队列、递增 [playbackEpoch] 并中止当前轮次。
     * @return 递增后的最新 [playbackEpoch]
     */
    fun hardCancel(): Long {
        val nextEpoch: Long
        synchronized(lock) {
            pcmQueue.clear()
            nextEpoch = epochCounter.incrementAndGet()
            state = PlaybackState.STOPPED
            gain = 1.0f
            fadeActive = false
            fadeStartGain = 1.0f
            fadeTargetGain = 1.0f
            fadeTotalSamples = 0
            fadeElapsedSamples = 0
        }
        onGainChanged?.invoke(1.0f)
        return nextEpoch
    }

    /**
     * 渲染下一段输出样本（应用平滑淡出/淡入包络）：
     * - [PlaybackState.SOFT_PAUSED]：若淡出尚未完成，则仅渲染淡出尾音直到增益降为 0，随后暂停推流返回 `null`（不消耗队列中未播帧）；
     * - [PlaybackState.PLAYING]：按 FIFO 顺序消费当前代际帧并应用淡入/常态增益；
     * - [PlaybackState.STOPPED]：返回 `null`。
     */
    fun renderNextSamples(sampleCount: Int): ShortArray? {
        if (sampleCount <= 0) return null
        val gainAfter: Float
        val output: ShortArray?
        synchronized(lock) {
            when (state) {
                PlaybackState.STOPPED -> return null
                PlaybackState.SOFT_PAUSED -> {
                    if (!fadeActive || fadeElapsedSamples >= fadeTotalSamples) {
                        gain = 0f
                        fadeActive = false
                        return null
                    }
                    val remainingFade = fadeTotalSamples - fadeElapsedSamples
                    val stepCount = minOf(sampleCount, remainingFade)
                    val out = ShortArray(stepCount)
                    val peekFrame = pcmQueue.firstOrNull()
                    for (i in 0 until stepCount) {
                        val sampleGain = advanceFadeGainLocked()
                        val rawSample = if (peekFrame != null && i < peekFrame.samples.size) {
                            peekFrame.samples[i].toFloat()
                        } else {
                            0f
                        }
                        out[i] = (rawSample * sampleGain).roundToInt()
                            .coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt())
                            .toShort()
                    }
                    output = out
                    gainAfter = gain
                }
                PlaybackState.PLAYING -> {
                    val currentEpoch = epochCounter.get()
                    while (pcmQueue.isNotEmpty() && pcmQueue.first().epoch != currentEpoch) {
                        pcmQueue.removeFirst()
                    }
                    if (pcmQueue.isEmpty()) {
                        return null
                    }
                    val collected = ShortArray(sampleCount)
                    var written = 0
                    while (written < sampleCount && pcmQueue.isNotEmpty()) {
                        val head = pcmQueue.first()
                        if (head.epoch != currentEpoch) {
                            pcmQueue.removeFirst()
                            continue
                        }
                        val need = sampleCount - written
                        if (head.samples.size <= need) {
                            pcmQueue.removeFirst()
                            for (s in head.samples) {
                                val sampleGain = advanceFadeGainLocked()
                                collected[written++] = (s.toFloat() * sampleGain).roundToInt()
                                    .coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt())
                                    .toShort()
                            }
                        } else {
                            for (i in 0 until need) {
                                val sampleGain = advanceFadeGainLocked()
                                collected[written++] = (head.samples[i].toFloat() * sampleGain).roundToInt()
                                    .coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt())
                                    .toShort()
                            }
                            val tail = head.samples.copyOfRange(need, head.samples.size)
                            pcmQueue.removeFirst()
                            pcmQueue.addFirst(PcmAudioFrame(epoch = head.epoch, samples = tail))
                        }
                    }
                    output = if (written == sampleCount) collected else collected.copyOf(written)
                    gainAfter = gain
                }
            }
        }
        onGainChanged?.invoke(gainAfter)
        return output
    }

    private fun fadeSamplesForMsLocked(durationMs: Int): Int {
        val clampedMs = durationMs.coerceAtLeast(1)
        return max(1, (sampleRateHz.toLong() * clampedMs / 1000L).toInt())
    }

    private fun advanceFadeGainLocked(): Float {
        if (!fadeActive || fadeTotalSamples <= 0) {
            return gain
        }
        fadeElapsedSamples += 1
        val progress = (fadeElapsedSamples.toFloat() / fadeTotalSamples.toFloat()).coerceIn(0f, 1f)
        gain = fadeStartGain + (fadeTargetGain - fadeStartGain) * progress
        if (fadeElapsedSamples >= fadeTotalSamples) {
            gain = fadeTargetGain
            fadeActive = false
        }
        return gain
    }
}
