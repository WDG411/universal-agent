package com.agentreact.android.core.audio

import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.sqrt

data class CapturedUtterance(
    val wavBytes: ByteArray,
    val durationSec: Float,
    val avgRms: Float,
)

data class VadFrameResult(
    val amplitude: Float,
    val speakingChanged: Boolean? = null,
    val pcmFramesToEmit: List<ByteArray> = emptyList(),
    val capturedUtterance: CapturedUtterance? = null,
)

/**
 * 纯 JVM 语音活动检测（VAD）分段器与 WAV 编码器：
 * - 零 Android 依赖，支持直接 JVM 单元测试；
 * - 实现 100ms 预滚缓冲（5 x 20ms）、能量门控起音检测、420ms 尾静音切分与最长句长保护。
 */
class VadSegmenter(
    private val sampleRate: Int = DEFAULT_SAMPLE_RATE,
    private val speechRmsThreshold: Float = DEFAULT_SPEECH_RMS_THRESHOLD,
    private val silenceEndMs: Long = DEFAULT_SILENCE_END_MS,
    private val minUtteranceMs: Long = DEFAULT_MIN_UTTERANCE_MS,
    private val maxUtteranceMs: Long = DEFAULT_MAX_UTTERANCE_MS,
    private val preRollFrames: Int = DEFAULT_PRE_ROLL_FRAMES,
) {
    companion object {
        const val DEFAULT_SAMPLE_RATE = 16_000
        const val DEFAULT_SPEECH_RMS_THRESHOLD = 0.022f
        const val DEFAULT_SILENCE_END_MS = 420L
        const val DEFAULT_MIN_UTTERANCE_MS = 320L
        const val DEFAULT_MAX_UTTERANCE_MS = 40_000L
        const val DEFAULT_PRE_ROLL_FRAMES = 5

        fun computeRms(samples: ShortArray, count: Int = samples.size): Float {
            if (count <= 0) return 0f
            var sum = 0.0
            for (i in 0 until count) {
                val norm = samples[i] / 32768.0
                sum += norm * norm
            }
            return sqrt(sum / count).toFloat()
        }

        fun shortsToLittleEndianBytes(samples: ShortArray, count: Int = samples.size): ByteArray {
            val buf = ByteBuffer.allocate(count * 2).order(ByteOrder.LITTLE_ENDIAN)
            for (i in 0 until count) buf.putShort(samples[i])
            return buf.array()
        }

        fun encodeWav(pcm: ByteArray, sampleRate: Int = DEFAULT_SAMPLE_RATE): ByteArray {
            val header = ByteBuffer.allocate(44).order(ByteOrder.LITTLE_ENDIAN).apply {
                put("RIFF".toByteArray(Charsets.US_ASCII))
                putInt(36 + pcm.size)
                put("WAVE".toByteArray(Charsets.US_ASCII))
                put("fmt ".toByteArray(Charsets.US_ASCII))
                putInt(16)
                putShort(1) // PCM
                putShort(1) // Mono
                putInt(sampleRate)
                putInt(sampleRate * 2)
                putShort(2)
                putShort(16)
                put("data".toByteArray(Charsets.US_ASCII))
                putInt(pcm.size)
            }
            return header.array() + pcm
        }
    }

    private val pcmBuffer = ByteArrayOutputStream()
    private val preRoll = ArrayDeque<ByteArray>(preRollFrames)
    private var inSpeech = false
    private var speechStartMs = 0L
    private var lastVoiceMs = 0L
    private var rmsSum = 0.0
    private var rmsFrames = 0

    fun reset(): Boolean {
        val wasSpeaking = inSpeech
        inSpeech = false
        speechStartMs = 0L
        lastVoiceMs = 0L
        rmsSum = 0.0
        rmsFrames = 0
        pcmBuffer.reset()
        preRoll.clear()
        return wasSpeaking
    }

    fun processFrame(
        samples: ShortArray,
        count: Int,
        nowMs: Long,
    ): VadFrameResult {
        val rms = computeRms(samples, count)
        val amplitude = (rms * 8f).coerceIn(0f, 1f)
        val frameBytes = shortsToLittleEndianBytes(samples, count)
        val framesToEmit = mutableListOf<ByteArray>()
        var speakingChanged: Boolean? = null
        var captured: CapturedUtterance? = null

        if (rms >= speechRmsThreshold) {
            if (!inSpeech) {
                inSpeech = true
                speechStartMs = nowMs
                pcmBuffer.reset()
                rmsSum = 0.0
                rmsFrames = 0
                for (preFrame in preRoll) {
                    pcmBuffer.write(preFrame)
                    framesToEmit.add(preFrame)
                }
                preRoll.clear()
                speakingChanged = true
            }
            lastVoiceMs = nowMs
        }

        if (inSpeech) {
            pcmBuffer.write(frameBytes)
            framesToEmit.add(frameBytes)
            rmsSum += rms
            rmsFrames += 1

            val elapsed = nowMs - speechStartMs
            val silentFor = nowMs - lastVoiceMs
            if (silentFor >= silenceEndMs || elapsed >= maxUtteranceMs) {
                inSpeech = false
                speakingChanged = false
                val pcm = pcmBuffer.toByteArray()
                pcmBuffer.reset()
                val durationSec = pcm.size / 2f / sampleRate
                if (durationSec * 1000f >= minUtteranceMs) {
                    val avgRms = if (rmsFrames > 0) (rmsSum / rmsFrames).toFloat() else 0f
                    captured = CapturedUtterance(
                        wavBytes = encodeWav(pcm, sampleRate),
                        durationSec = durationSec,
                        avgRms = avgRms,
                    )
                }
            }
        } else {
            if (preRoll.size >= preRollFrames) {
                preRoll.removeFirst()
            }
            preRoll.addLast(frameBytes)
        }

        return VadFrameResult(
            amplitude = amplitude,
            speakingChanged = speakingChanged,
            pcmFramesToEmit = framesToEmit,
            capturedUtterance = captured,
        )
    }
}
