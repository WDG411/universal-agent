package com.agentreact.android.core.audio

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaPlayer
import android.media.MediaRecorder
import android.media.audiofx.AcousticEchoCanceler
import android.media.audiofx.AutomaticGainControl
import android.media.audiofx.NoiseSuppressor
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicLong
import kotlin.math.sqrt

enum class AudioRoute { SPEAKER, EARPIECE, BLUETOOTH }

/**
 * 原生 Android 通信级音频引擎：
 * - AudioManager.MODE_IN_COMMUNICATION + 硬件级 AcousticEchoCanceler / NoiseSuppressor / AGC
 * - 16kHz 单声道 PCM 采集 + 100ms 预滚缓冲 + 快速能量门控 VAD（420ms 尾静音切分）
 * - 支持边说话边吐出 20ms PCM 帧（用于 WebSocket 全双工实时推流）
 * - 常驻低延迟 AudioTrack 流式播报 24kHz PCM 分片（零落盘、零 MediaPlayer 冷启动、句间无缝衔接）
 * - 保留 MediaPlayer 兜底支持传统 MP3/WAV 整帧播放，所有播放访问统一加锁串行化
 */
class NativeAudioEngine(private val context: Context) {

    companion object {
        const val SAMPLE_RATE = 16_000
        const val DEFAULT_PCM_PLAYBACK_RATE = 24_000
        private const val SPEECH_RMS_THRESHOLD = 0.022f
        private const val SILENCE_END_MS = 420L
        private const val MIN_UTTERANCE_MS = 320L
        private const val MAX_UTTERANCE_MS = 40_000L
        private const val PRE_ROLL_FRAMES = 5 // 5 * 20ms = 100ms 预滚，避免首字被切
        private const val MAX_CONSECUTIVE_READ_ERRORS = 5
    }

    private val audioManager = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
    private val playbackLock = Any()
    private var playbackExecutor: ExecutorService? = null
    private val playbackGen = AtomicLong(0L)
    private var audioRecord: AudioRecord? = null
    private var aec: AcousticEchoCanceler? = null
    private var ns: NoiseSuppressor? = null
    private var agc: AutomaticGainControl? = null
    private var captureJob: Job? = null
    private var mediaPlayer: MediaPlayer? = null
    private var activeTempFile: File? = null
    private var pcmTrack: AudioTrack? = null
    private var pcmTrackRate: Int = 0

    @Volatile
    private var muted: Boolean = false

    @Volatile
    private var currentVolume: Float = 1.0f

    private fun getOrCreatePlaybackExecutor(): ExecutorService = synchronized(playbackLock) {
        val current = playbackExecutor
        if (current != null && !current.isShutdown) {
            current
        } else {
            Executors.newSingleThreadExecutor().also { playbackExecutor = it }
        }
    }

    fun configureCommunicationAudio(route: AudioRoute) {
        audioManager.mode = AudioManager.MODE_IN_COMMUNICATION
        @Suppress("DEPRECATION")
        when (route) {
            AudioRoute.SPEAKER -> {
                audioManager.stopBluetoothSco()
                audioManager.isBluetoothScoOn = false
                audioManager.isSpeakerphoneOn = true
            }
            AudioRoute.EARPIECE -> {
                audioManager.stopBluetoothSco()
                audioManager.isBluetoothScoOn = false
                audioManager.isSpeakerphoneOn = false
            }
            AudioRoute.BLUETOOTH -> {
                audioManager.isSpeakerphoneOn = false
                audioManager.startBluetoothSco()
                audioManager.isBluetoothScoOn = true
            }
        }
    }

    fun setMuted(isMuted: Boolean) {
        muted = isMuted
    }

    fun setPlaybackVolume(volume: Float) {
        val clamped = volume.coerceIn(0f, 1f)
        currentVolume = clamped
        synchronized(playbackLock) {
            runCatching { mediaPlayer?.setVolume(clamped, clamped) }
            runCatching { pcmTrack?.setVolume(clamped) }
        }
    }

    @SuppressLint("MissingPermission")
    fun startCapture(
        scope: CoroutineScope,
        onAmplitude: (Float) -> Unit,
        onSpeakingChanged: (Boolean) -> Unit,
        onPcmFrame: ((ByteArray) -> Unit)? = null,
        onError: ((String) -> Unit)? = null,
        onUtteranceCaptured: (wavBytes: ByteArray, durationSec: Float, rms: Float) -> Unit,
    ) {
        stopCapture()
        val rawMinBuf = AudioRecord.getMinBufferSize(
            SAMPLE_RATE,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT,
        )
        if (rawMinBuf <= 0) {
            onError?.invoke("麦克风采集参数不受当前设备支持")
            return
        }
        val minBuf = rawMinBuf.coerceAtLeast(SAMPLE_RATE / 5 * 2)

        val record = runCatching {
            AudioRecord(
                MediaRecorder.AudioSource.VOICE_COMMUNICATION,
                SAMPLE_RATE,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
                minBuf * 2,
            )
        }.getOrElse { err ->
            onError?.invoke("麦克风初始化失败：${err.message ?: "请检查录音权限"}")
            return
        }

        if (record.state != AudioRecord.STATE_INITIALIZED) {
            runCatching { record.release() }
            onError?.invoke("麦克风未就绪，可能正被其他应用占用")
            return
        }
        audioRecord = record

        val sessionId = record.audioSessionId
        if (AcousticEchoCanceler.isAvailable()) {
            aec = runCatching { AcousticEchoCanceler.create(sessionId)?.apply { enabled = true } }.getOrNull()
        }
        if (NoiseSuppressor.isAvailable()) {
            ns = runCatching { NoiseSuppressor.create(sessionId)?.apply { enabled = true } }.getOrNull()
        }
        if (AutomaticGainControl.isAvailable()) {
            agc = runCatching { AutomaticGainControl.create(sessionId)?.apply { enabled = true } }.getOrNull()
        }

        val started = runCatching { record.startRecording() }.isSuccess &&
            record.recordingState == AudioRecord.RECORDSTATE_RECORDING
        if (!started) {
            stopCapture()
            onError?.invoke("无法启动麦克风采集，请重试")
            return
        }

        captureJob = scope.launch(Dispatchers.IO) {
            val frameShorts = ShortArray(SAMPLE_RATE / 50) // 20ms 帧
            val pcmBuffer = ByteArrayOutputStream()
            val preRoll = ArrayDeque<ByteArray>(PRE_ROLL_FRAMES)
            var inSpeech = false
            var speechStartMs = 0L
            var lastVoiceMs = 0L
            var rmsSum = 0.0
            var rmsFrames = 0
            var consecutiveReadErrors = 0

            while (isActive) {
                val read = record.read(frameShorts, 0, frameShorts.size)
                if (read < 0) {
                    consecutiveReadErrors += 1
                    if (read == AudioRecord.ERROR_DEAD_OBJECT || consecutiveReadErrors >= MAX_CONSECUTIVE_READ_ERRORS) {
                        onError?.invoke("麦克风采集异常中断（错误码 $read）")
                        break
                    }
                    delay(20L)
                    continue
                }
                if (read == 0) {
                    delay(10L)
                    continue
                }
                consecutiveReadErrors = 0

                if (muted) {
                    if (inSpeech) {
                        inSpeech = false
                        pcmBuffer.reset()
                        onSpeakingChanged(false)
                    }
                    preRoll.clear()
                    onAmplitude(0f)
                    continue
                }

                val rms = computeRms(frameShorts, read)
                onAmplitude((rms * 8f).coerceIn(0f, 1f))
                val now = System.currentTimeMillis()
                val frameBytes = shortsToLittleEndianBytes(frameShorts, read)

                if (rms >= SPEECH_RMS_THRESHOLD) {
                    if (!inSpeech) {
                        inSpeech = true
                        speechStartMs = now
                        pcmBuffer.reset()
                        rmsSum = 0.0
                        rmsFrames = 0
                        for (preFrame in preRoll) {
                            pcmBuffer.write(preFrame)
                            onPcmFrame?.invoke(preFrame)
                        }
                        preRoll.clear()
                        onSpeakingChanged(true)
                    }
                    lastVoiceMs = now
                }

                if (inSpeech) {
                    pcmBuffer.write(frameBytes)
                    onPcmFrame?.invoke(frameBytes)
                    rmsSum += rms
                    rmsFrames += 1

                    val elapsed = now - speechStartMs
                    val silentFor = now - lastVoiceMs
                    if (silentFor >= SILENCE_END_MS || elapsed >= MAX_UTTERANCE_MS) {
                        inSpeech = false
                        onSpeakingChanged(false)
                        val pcm = pcmBuffer.toByteArray()
                        pcmBuffer.reset()
                        val durationSec = pcm.size / 2f / SAMPLE_RATE
                        if (durationSec * 1000f >= MIN_UTTERANCE_MS) {
                            val avgRms = if (rmsFrames > 0) (rmsSum / rmsFrames).toFloat() else 0f
                            onUtteranceCaptured(encodeWav(pcm, SAMPLE_RATE), durationSec, avgRms)
                        }
                    }
                } else {
                    if (preRoll.size >= PRE_ROLL_FRAMES) {
                        preRoll.removeFirst()
                    }
                    preRoll.addLast(frameBytes)
                }
            }
        }
    }

    private fun ensurePcmTrackLocked(sampleRate: Int): AudioTrack? {
        val existing = pcmTrack
        if (existing != null && pcmTrackRate == sampleRate && existing.state == AudioTrack.STATE_INITIALIZED) {
            if (existing.playState != AudioTrack.PLAYSTATE_PLAYING) {
                runCatching { existing.play() }
            }
            runCatching { existing.setVolume(currentVolume) }
            return existing
        }
        releasePcmTrackLocked()
        val rawMin = AudioTrack.getMinBufferSize(
            sampleRate,
            AudioFormat.CHANNEL_OUT_MONO,
            AudioFormat.ENCODING_PCM_16BIT,
        )
        if (rawMin <= 0) return null
        val bufferSize = (rawMin * 2).coerceAtLeast(sampleRate / 5 * 2)
        val track = runCatching {
            AudioTrack.Builder()
                .setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
                        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                        .build()
                )
                .setAudioFormat(
                    AudioFormat.Builder()
                        .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                        .setSampleRate(sampleRate)
                        .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
                        .build()
                )
                .setTransferMode(AudioTrack.MODE_STREAM)
                .setBufferSizeInBytes(bufferSize)
                .build()
        }.getOrNull() ?: return null

        if (track.state != AudioTrack.STATE_INITIALIZED) {
            runCatching { track.release() }
            return null
        }
        runCatching {
            track.setVolume(currentVolume)
            track.play()
        }
        pcmTrack = track
        pcmTrackRate = sampleRate
        return track
    }

    /**
     * 低延迟写入原始 s16le 单声道 PCM 分片至常驻 AudioTrack，零写盘、零解码冷启动。
     */
    fun writePcmChunk(bytes: ByteArray, sampleRate: Int = DEFAULT_PCM_PLAYBACK_RATE, onWritten: () -> Unit) {
        val gen = playbackGen.get()
        val executor = getOrCreatePlaybackExecutor()
        runCatching {
            executor.execute {
                if (playbackGen.get() != gen) {
                    onWritten()
                    return@execute
                }
                val track = synchronized(playbackLock) {
                    releaseMediaPlayerLocked()
                    ensurePcmTrackLocked(sampleRate)
                }
                if (track != null && bytes.isNotEmpty()) {
                    var offset = 0
                    while (offset < bytes.size && playbackGen.get() == gen) {
                        val written = runCatching {
                            track.write(bytes, offset, bytes.size - offset, AudioTrack.WRITE_BLOCKING)
                        }.getOrDefault(-1)
                        if (written <= 0) break
                        offset += written
                    }
                }
                onWritten()
            }
        }.onFailure {
            onWritten()
        }
    }

    fun playEncodedChunk(bytes: ByteArray, mediaType: String, onFinished: () -> Unit) {
        val gen = playbackGen.incrementAndGet()
        val executor = getOrCreatePlaybackExecutor()
        runCatching {
            executor.execute {
                if (playbackGen.get() != gen) return@execute
                synchronized(playbackLock) {
                    releasePcmTrackLocked()
                    releaseMediaPlayerLocked()
                }
                val ext = if (mediaType.contains("wav", ignoreCase = true)) "wav" else "mp3"
                val tempFile = runCatching {
                    File.createTempFile("voice_chunk_", ".$ext", context.cacheDir).apply {
                        writeBytes(bytes)
                    }
                }.getOrNull() ?: run {
                    onFinished()
                    return@execute
                }
                if (playbackGen.get() != gen) {
                    tempFile.delete()
                    return@execute
                }

                runCatching {
                    val player = MediaPlayer().apply {
                        setAudioAttributes(
                            AudioAttributes.Builder()
                                .setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
                                .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                                .build()
                        )
                        setDataSource(tempFile.absolutePath)
                        setVolume(currentVolume, currentVolume)
                        setOnCompletionListener {
                            tempFile.delete()
                            if (playbackGen.get() == gen) onFinished()
                        }
                        setOnErrorListener { _, _, _ ->
                            tempFile.delete()
                            if (playbackGen.get() == gen) onFinished()
                            true
                        }
                        prepare()
                    }
                    val started = synchronized(playbackLock) {
                        if (playbackGen.get() == gen) {
                            activeTempFile = tempFile
                            mediaPlayer = player
                            player.setVolume(currentVolume, currentVolume)
                            player.start()
                            true
                        } else {
                            false
                        }
                    }
                    if (!started) {
                        runCatching { player.release() }
                        tempFile.delete()
                    }
                }.onFailure {
                    tempFile.delete()
                    if (playbackGen.get() == gen) onFinished()
                }
            }
        }.onFailure {
            if (playbackGen.get() == gen) onFinished()
        }
    }

    fun stopPlayback() {
        playbackGen.incrementAndGet()
        // 立即暂停并冲刷 AudioTrack 缓冲区，让打断在毫秒内静音，无需等当前 write 阻塞结束。
        synchronized(playbackLock) {
            runCatching {
                pcmTrack?.pause()
                pcmTrack?.flush()
            }
        }
        val exec = synchronized(playbackLock) { playbackExecutor }
        if (exec != null && !exec.isShutdown) {
            runCatching {
                exec.execute {
                    synchronized(playbackLock) { releasePlayerLocked() }
                }
            }
        } else {
            synchronized(playbackLock) { releasePlayerLocked() }
        }
    }

    private fun releaseMediaPlayerLocked() {
        runCatching { mediaPlayer?.stop() }
        runCatching { mediaPlayer?.release() }
        mediaPlayer = null
        activeTempFile?.delete()
        activeTempFile = null
    }

    private fun releasePcmTrackLocked() {
        runCatching { pcmTrack?.pause() }
        runCatching { pcmTrack?.flush() }
        runCatching { pcmTrack?.stop() }
        runCatching { pcmTrack?.release() }
        pcmTrack = null
        pcmTrackRate = 0
    }

    private fun releasePlayerLocked() {
        releaseMediaPlayerLocked()
        releasePcmTrackLocked()
    }

    fun stopCapture() {
        captureJob?.cancel()
        captureJob = null
        runCatching { audioRecord?.stop() }
        runCatching { audioRecord?.release() }
        audioRecord = null
        runCatching { aec?.release() }; aec = null
        runCatching { ns?.release() }; ns = null
        runCatching { agc?.release() }; agc = null
    }

    fun release() {
        stopCapture()
        playbackGen.incrementAndGet()
        val exec = synchronized(playbackLock) {
            val current = playbackExecutor
            playbackExecutor = null
            releasePlayerLocked()
            current
        }
        exec?.shutdownNow()
        audioManager.mode = AudioManager.MODE_NORMAL
        @Suppress("DEPRECATION")
        audioManager.isSpeakerphoneOn = false
    }

    private fun computeRms(samples: ShortArray, count: Int): Float {
        var sum = 0.0
        for (i in 0 until count) {
            val norm = samples[i] / 32768.0
            sum += norm * norm
        }
        return sqrt(sum / count).toFloat()
    }

    private fun shortsToLittleEndianBytes(samples: ShortArray, count: Int): ByteArray {
        val buf = ByteBuffer.allocate(count * 2).order(ByteOrder.LITTLE_ENDIAN)
        for (i in 0 until count) buf.putShort(samples[i])
        return buf.array()
    }

    private fun encodeWav(pcm: ByteArray, sampleRate: Int): ByteArray {
        val header = ByteBuffer.allocate(44).order(ByteOrder.LITTLE_ENDIAN).apply {
            put("RIFF".toByteArray())
            putInt(36 + pcm.size)
            put("WAVE".toByteArray())
            put("fmt ".toByteArray())
            putInt(16)
            putShort(1) // PCM
            putShort(1) // Mono
            putInt(sampleRate)
            putInt(sampleRate * 2)
            putShort(2)
            putShort(16)
            put("data".toByteArray())
            putInt(pcm.size)
        }
        return header.array() + pcm
    }
}
