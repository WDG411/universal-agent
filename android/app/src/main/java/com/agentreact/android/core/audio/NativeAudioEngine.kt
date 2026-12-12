package com.agentreact.android.core.audio

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.os.Build
import androidx.core.content.ContextCompat
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaPlayer
import android.media.MediaRecorder
import android.media.audiofx.AcousticEchoCanceler
import android.media.audiofx.AutomaticGainControl
import android.media.audiofx.NoiseSuppressor
import com.agentreact.android.voice.VoiceAudioPort
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import java.io.File
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicLong

enum class AudioRoute { SPEAKER, EARPIECE, BLUETOOTH }

/**
 * 原生 Android 通信级音频引擎（实现 [VoiceAudioPort]）：
 * - AudioManager.MODE_IN_COMMUNICATION + 硬件级 AcousticEchoCanceler / NoiseSuppressor / AGC
 * - 16kHz 单声道 PCM 采集，VAD 分段与 WAV 封装委托给纯 JVM 模块 [VadSegmenter]；
 *   采集资源的 `release()` 统一收口到采集协程 `finally` 块，消除 `read()` 与 `release()` 并发竞态；
 * - 常驻低延迟 AudioTrack 流式播报 24kHz PCM 分片（零落盘、零 MediaPlayer 冷启动、句间无缝衔接）；
 * - 保留 MediaPlayer 兜底支持传统 MP3/WAV 整帧播放，所有播放访问及销毁统一经 `playbackExecutor` 串行化。
 */
class NativeAudioEngine(private val context: Context) : VoiceAudioPort {

    companion object {
        const val SAMPLE_RATE = VadSegmenter.DEFAULT_SAMPLE_RATE
        const val DEFAULT_PCM_PLAYBACK_RATE = 24_000
        private const val MAX_CONSECUTIVE_READ_ERRORS = 5
    }

    private val audioManager = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
    private val playbackLock = Any()
    private val captureLock = Any()
    private val captureMutex = Mutex()
    private val captureGen = AtomicLong(0L)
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
    private var captureStopping: Boolean = false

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

    private fun hasBluetoothConnectPermission(): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return true
        return ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.BLUETOOTH_CONNECT,
        ) == PackageManager.PERMISSION_GRANTED
    }

    override fun configureCommunicationAudio(route: AudioRoute) {
        runCatching { audioManager.mode = AudioManager.MODE_IN_COMMUNICATION }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            val devices = runCatching { audioManager.availableCommunicationDevices }.getOrDefault(emptyList())
            val speakerDevice = devices.firstOrNull { it.type == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER }
            val earpieceDevice = devices.firstOrNull {
                it.type == AudioDeviceInfo.TYPE_WIRED_HEADSET ||
                    it.type == AudioDeviceInfo.TYPE_USB_HEADSET ||
                    it.type == AudioDeviceInfo.TYPE_BUILTIN_EARPIECE
            }
            when (route) {
                AudioRoute.SPEAKER -> {
                    if (speakerDevice != null) {
                        runCatching { audioManager.setCommunicationDevice(speakerDevice) }
                    } else {
                        runCatching { audioManager.clearCommunicationDevice() }
                    }
                }
                AudioRoute.EARPIECE -> {
                    if (earpieceDevice != null) {
                        runCatching { audioManager.setCommunicationDevice(earpieceDevice) }
                    } else {
                        runCatching { audioManager.clearCommunicationDevice() }
                    }
                }
                AudioRoute.BLUETOOTH -> {
                    val btDevice = if (hasBluetoothConnectPermission()) {
                        devices.firstOrNull {
                            it.type == AudioDeviceInfo.TYPE_BLUETOOTH_SCO ||
                                it.type == AudioDeviceInfo.TYPE_BLE_HEADSET
                        }
                    } else {
                        null
                    }
                    val switched = btDevice != null && runCatching {
                        audioManager.setCommunicationDevice(btDevice)
                    }.getOrDefault(false)
                    if (!switched) {
                        // 缺少 BLUETOOTH_CONNECT 权限、设备未连接或系统抛出 SecurityException 时安全降级
                        if (speakerDevice != null) {
                            runCatching { audioManager.setCommunicationDevice(speakerDevice) }
                        } else {
                            runCatching { audioManager.clearCommunicationDevice() }
                        }
                    }
                }
            }
            return
        }

        @Suppress("DEPRECATION")
        when (route) {
            AudioRoute.SPEAKER -> {
                runCatching {
                    audioManager.stopBluetoothSco()
                    audioManager.isBluetoothScoOn = false
                    audioManager.isSpeakerphoneOn = true
                }
            }
            AudioRoute.EARPIECE -> {
                runCatching {
                    audioManager.stopBluetoothSco()
                    audioManager.isBluetoothScoOn = false
                    audioManager.isSpeakerphoneOn = false
                }
            }
            AudioRoute.BLUETOOTH -> {
                val switched = hasBluetoothConnectPermission() && runCatching {
                    audioManager.isSpeakerphoneOn = false
                    audioManager.startBluetoothSco()
                    audioManager.isBluetoothScoOn = true
                    true
                }.getOrDefault(false)
                if (!switched) {
                    runCatching {
                        audioManager.stopBluetoothSco()
                        audioManager.isBluetoothScoOn = false
                        audioManager.isSpeakerphoneOn = true
                    }
                }
            }
        }
    }

    override fun setMuted(isMuted: Boolean) {
        muted = isMuted
    }

    override fun setPlaybackVolume(volume: Float) {
        val clamped = volume.coerceIn(0f, 1f)
        currentVolume = clamped
        synchronized(playbackLock) {
            runCatching { mediaPlayer?.setVolume(clamped, clamped) }
            runCatching { pcmTrack?.setVolume(clamped) }
        }
    }

    @SuppressLint("MissingPermission")
    override fun startCapture(
        scope: CoroutineScope,
        onAmplitude: (Float) -> Unit,
        onSpeakingChanged: (Boolean) -> Unit,
        onPcmFrame: ((ByteArray) -> Unit)?,
        onError: ((String) -> Unit)?,
        onUtteranceCaptured: (wavBytes: ByteArray, durationSec: Float, rms: Float) -> Unit,
    ) {
        val prevJob = stopCaptureInternal()
        val myGen = captureGen.incrementAndGet()
        synchronized(captureLock) {
            captureStopping = false
        }

        val job = scope.launch(Dispatchers.IO) {
            prevJob?.join()
            captureMutex.withLock {
                if (!isActive || captureStopping || captureGen.get() != myGen) return@withLock

                val rawMinBuf = AudioRecord.getMinBufferSize(
                    SAMPLE_RATE,
                    AudioFormat.CHANNEL_IN_MONO,
                    AudioFormat.ENCODING_PCM_16BIT,
                )
                if (rawMinBuf <= 0) {
                    onError?.invoke("麦克风采集参数不受当前设备支持")
                    return@withLock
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
                    return@withLock
                }

                if (record.state != AudioRecord.STATE_INITIALIZED) {
                    runCatching { record.release() }
                    onError?.invoke("麦克风未就绪，可能正被其他应用占用")
                    return@withLock
                }

                val sessionId = record.audioSessionId
                val localAec = if (AcousticEchoCanceler.isAvailable()) {
                    runCatching { AcousticEchoCanceler.create(sessionId)?.apply { enabled = true } }.getOrNull()
                } else {
                    null
                }
                val localNs = if (NoiseSuppressor.isAvailable()) {
                    runCatching { NoiseSuppressor.create(sessionId)?.apply { enabled = true } }.getOrNull()
                } else {
                    null
                }
                val localAgc = if (AutomaticGainControl.isAvailable()) {
                    runCatching { AutomaticGainControl.create(sessionId)?.apply { enabled = true } }.getOrNull()
                } else {
                    null
                }

                val started = runCatching { record.startRecording() }.isSuccess &&
                    record.recordingState == AudioRecord.RECORDSTATE_RECORDING
                if (!started) {
                    releaseCaptureResources(record, localAec, localNs, localAgc)
                    onError?.invoke("无法启动麦克风采集，请重试")
                    return@withLock
                }

                synchronized(captureLock) {
                    if (captureGen.get() != myGen || captureStopping) {
                        releaseCaptureResources(record, localAec, localNs, localAgc)
                        return@withLock
                    }
                    audioRecord = record
                    aec = localAec
                    ns = localNs
                    agc = localAgc
                }

                val frameShorts = ShortArray(SAMPLE_RATE / 50) // 20ms 帧
                val segmenter = VadSegmenter(sampleRate = SAMPLE_RATE)
                var consecutiveReadErrors = 0

                try {
                    while (isActive && !captureStopping && captureGen.get() == myGen) {
                        val read = record.read(frameShorts, 0, frameShorts.size)
                        if (!isActive || captureStopping || captureGen.get() != myGen) break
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
                            if (segmenter.reset()) {
                                onSpeakingChanged(false)
                            }
                            onAmplitude(0f)
                            continue
                        }

                        val frameResult = segmenter.processFrame(
                            samples = frameShorts,
                            count = read,
                            nowMs = System.currentTimeMillis(),
                        )
                        onAmplitude(frameResult.amplitude)
                        if (frameResult.speakingChanged == true) {
                            onSpeakingChanged(true)
                        }
                        frameResult.pcmFramesToEmit.forEach { pcm ->
                            onPcmFrame?.invoke(pcm)
                        }
                        if (frameResult.speakingChanged == false) {
                            onSpeakingChanged(false)
                        }
                        frameResult.capturedUtterance?.let { utterance ->
                            onUtteranceCaptured(utterance.wavBytes, utterance.durationSec, utterance.avgRms)
                        }
                    }
                } finally {
                    releaseCaptureResources(record, localAec, localNs, localAgc)
                }
            }
        }
        synchronized(captureLock) {
            if (captureGen.get() == myGen) {
                captureJob = job
            } else {
                job.cancel()
            }
        }
    }

    private fun releaseCaptureResources(
        targetRecord: AudioRecord?,
        targetAec: AcousticEchoCanceler?,
        targetNs: NoiseSuppressor?,
        targetAgc: AutomaticGainControl?,
    ) {
        runCatching { targetRecord?.stop() }
        runCatching { targetRecord?.release() }
        runCatching { targetAec?.release() }
        runCatching { targetNs?.release() }
        runCatching { targetAgc?.release() }
        synchronized(captureLock) {
            if (audioRecord === targetRecord) audioRecord = null
            if (aec === targetAec) aec = null
            if (ns === targetNs) ns = null
            if (agc === targetAgc) agc = null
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

    override fun writePcmChunk(bytes: ByteArray, sampleRate: Int, onWritten: () -> Unit) {
        val gen = playbackGen.get()
        val executor = getOrCreatePlaybackExecutor()
        runCatching {
            executor.execute {
                if (playbackGen.get() != gen) {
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
                if (playbackGen.get() == gen) {
                    onWritten()
                }
            }
        }.onFailure {
            if (playbackGen.get() == gen) {
                onWritten()
            }
        }
    }

    override fun playEncodedChunk(bytes: ByteArray, mediaType: String, onFinished: () -> Unit) {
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

                var createdPlayer: MediaPlayer? = null
                runCatching {
                    val player = MediaPlayer().also { createdPlayer = it }.apply {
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
                            createdPlayer = null
                            player.setVolume(currentVolume, currentVolume)
                            player.start()
                            true
                        } else {
                            false
                        }
                    }
                    if (!started) {
                        createdPlayer = null
                        runCatching { player.release() }
                        tempFile.delete()
                    }
                }.onFailure {
                    runCatching { createdPlayer?.release() }
                    tempFile.delete()
                    if (playbackGen.get() == gen) onFinished()
                }
            }
        }.onFailure {
            if (playbackGen.get() == gen) onFinished()
        }
    }

    override fun stopPlayback() {
        playbackGen.incrementAndGet()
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

    private fun stopCaptureInternal(): Job? {
        captureGen.incrementAndGet()
        val job: Job?
        val recordToStop: AudioRecord?
        val leftoverAec: AcousticEchoCanceler?
        val leftoverNs: NoiseSuppressor?
        val leftoverAgc: AutomaticGainControl?
        synchronized(captureLock) {
            captureStopping = true
            job = captureJob
            captureJob = null
            recordToStop = audioRecord
            leftoverAec = aec
            leftoverNs = ns
            leftoverAgc = agc
        }
        // 仅唤醒阻塞中的 read()，真正的 AudioRecord/AEC/NS/AGC release 统一在采集协程 finally 块执行
        runCatching { recordToStop?.stop() }
        if (job != null) {
            job.cancel()
        } else {
            releaseCaptureResources(recordToStop, leftoverAec, leftoverNs, leftoverAgc)
        }
        return job
    }

    override fun stopCapture() {
        stopCaptureInternal()
    }

    override fun release() {
        stopCapture()
        playbackGen.incrementAndGet()
        val exec = synchronized(playbackLock) {
            runCatching {
                pcmTrack?.pause()
                pcmTrack?.flush()
            }
            val current = playbackExecutor
            playbackExecutor = null
            current
        }
        if (exec != null && !exec.isShutdown) {
            runCatching {
                exec.execute {
                    synchronized(playbackLock) { releasePlayerLocked() }
                }
            }.onFailure {
                synchronized(playbackLock) { releasePlayerLocked() }
            }
            exec.shutdown()
        } else {
            synchronized(playbackLock) { releasePlayerLocked() }
        }
        runCatching { audioManager.mode = AudioManager.MODE_NORMAL }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            runCatching { audioManager.clearCommunicationDevice() }
        } else {
            @Suppress("DEPRECATION")
            runCatching {
                audioManager.stopBluetoothSco()
                audioManager.isBluetoothScoOn = false
                audioManager.isSpeakerphoneOn = false
            }
        }
    }
}
