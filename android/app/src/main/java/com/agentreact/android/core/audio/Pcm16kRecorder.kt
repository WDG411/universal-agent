package com.agentreact.android.core.audio

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import androidx.core.content.ContextCompat
import java.io.ByteArrayOutputStream
import java.util.concurrent.atomic.AtomicBoolean

/**
 * 轻量级 16kHz 单声道 16-bit PCM 录音器（用于代打电话「按住说话」耳语转写）：
 * - 使用 `VOICE_RECOGNITION` 音频源（失败回退 `MIC`），不切换全局通话音频模式，避免干扰蓝牙 SCO；
 * - 单次录音硬限 25 秒（800 KB 原始 PCM，Base64 约 1.07 MB，严格低于网关 2 MB 上限）。
 */
class Pcm16kRecorder(
    private val context: Context,
) {
    companion object {
        const val SAMPLE_RATE_HZ = 16_000
        const val MIN_VALID_BYTES = 6_400 // ~200ms @ 16kHz 16-bit mono
        private const val MAX_PCM_BYTES = SAMPLE_RATE_HZ * 2 * 25 // 25s
    }

    private val lock = Any()
    private val recording = AtomicBoolean(false)
    private var audioRecord: AudioRecord? = null
    private var workerThread: Thread? = null
    private var bufferStream = ByteArrayOutputStream()

    fun hasRecordPermission(): Boolean =
        ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.RECORD_AUDIO,
        ) == PackageManager.PERMISSION_GRANTED

    @SuppressLint("MissingPermission")
    fun start(): Result<Unit> = synchronized(lock) {
        if (!hasRecordPermission()) {
            return Result.failure(IllegalStateException("缺少麦克风录音权限"))
        }
        stopAndReleaseLocked(discard = true)

        val minBuf = AudioRecord.getMinBufferSize(
            SAMPLE_RATE_HZ,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT,
        )
        if (minBuf <= 0) {
            return Result.failure(IllegalStateException("当前设备不支持 16kHz 录音"))
        }
        val bufferSize = (minBuf * 2).coerceAtLeast(6_400)

        val record = createAudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION, bufferSize)
            ?: createAudioRecord(MediaRecorder.AudioSource.MIC, bufferSize)
            ?: return Result.failure(IllegalStateException("无法初始化麦克风录音设备"))

        val output = ByteArrayOutputStream(32_768)
        bufferStream = output
        audioRecord = record
        recording.set(true)

        return try {
            record.startRecording()
            val thread = Thread(
                {
                    val chunk = ByteArray(3_200) // 100ms
                    while (recording.get()) {
                        val read = runCatching { record.read(chunk, 0, chunk.size) }.getOrDefault(-1)
                        if (read > 0) {
                            synchronized(output) {
                                val remaining = MAX_PCM_BYTES - output.size()
                                if (remaining <= 0) {
                                    recording.set(false)
                                } else {
                                    output.write(chunk, 0, minOf(read, remaining))
                                }
                            }
                        } else if (read < 0) {
                            break
                        }
                    }
                },
                "pcm16k-whisper-recorder",
            )
            workerThread = thread
            thread.start()
            Result.success(Unit)
        } catch (err: Exception) {
            stopAndReleaseLocked(discard = true)
            Result.failure(IllegalStateException("启动录音失败：${err.message ?: "未知错误"}", err))
        }
    }

    fun stop(): ByteArray = synchronized(lock) {
        stopAndReleaseLocked(discard = false)
    }

    fun cancel() {
        synchronized(lock) {
            stopAndReleaseLocked(discard = true)
        }
    }

    @SuppressLint("MissingPermission")
    private fun createAudioRecord(source: Int, bufferSize: Int): AudioRecord? {
        val candidate = runCatching {
            AudioRecord(
                source,
                SAMPLE_RATE_HZ,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
                bufferSize,
            )
        }.getOrNull() ?: return null
        return if (candidate.state == AudioRecord.STATE_INITIALIZED) {
            candidate
        } else {
            runCatching { candidate.release() }
            null
        }
    }

    private fun stopAndReleaseLocked(discard: Boolean): ByteArray {
        recording.set(false)
        val record = audioRecord
        audioRecord = null
        if (record != null) {
            runCatching {
                if (record.recordingState == AudioRecord.RECORDSTATE_RECORDING) {
                    record.stop()
                }
            }
        }
        val thread = workerThread
        workerThread = null
        if (thread != null && thread !== Thread.currentThread()) {
            runCatching { thread.join(400L) }
        }
        if (record != null) {
            runCatching { record.release() }
        }
        val bytes = synchronized(bufferStream) {
            if (discard) ByteArray(0) else bufferStream.toByteArray()
        }
        bufferStream = ByteArrayOutputStream()
        return bytes
    }
}
