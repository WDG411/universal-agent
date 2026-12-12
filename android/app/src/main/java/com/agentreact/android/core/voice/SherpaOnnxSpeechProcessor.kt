package com.agentreact.android.core.voice

import com.k2fsa.sherpa.onnx.OfflineModelConfig
import com.k2fsa.sherpa.onnx.OfflineRecognizer
import com.k2fsa.sherpa.onnx.OfflineRecognizerConfig
import com.k2fsa.sherpa.onnx.OfflineSenseVoiceModelConfig
import com.k2fsa.sherpa.onnx.OnlineModelConfig
import com.k2fsa.sherpa.onnx.OnlineRecognizer
import com.k2fsa.sherpa.onnx.OnlineRecognizerConfig
import com.k2fsa.sherpa.onnx.OnlineStream
import com.k2fsa.sherpa.onnx.OnlineTransducerModelConfig
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import java.io.File

/**
 * 端侧流式 ASR 增量解码会话（由 [OnDeviceSpeechProcessor.openZipformerSession] 创建）。
 */
interface OnDeviceStreamingAsrSession {
    fun acceptPcm(samples: FloatArray, sampleRate: Int): String
    fun finish(): String
    fun reset()
    fun release()
}

/**
 * 端侧语音识别端口契约（TTS 固定走服务端 GPU，仅提供端侧 ASR 推理）。
 */
interface OnDeviceSpeechProcessor {
    fun resolveReadiness(): OnDeviceAsrReadiness
    suspend fun prewarmSenseVoice(asrDir: File) {}
    suspend fun prewarmZipformer(asrDir: File) {}
    suspend fun transcribeSenseVoicePcm(asrDir: File, samples: FloatArray, sampleRate: Int): String?
    suspend fun openZipformerSession(asrDir: File): OnDeviceStreamingAsrSession?
    fun release()
}

/**
 * 基于官方 `sherpa-onnx 1.13.8 (arm64-v8a)` 原生 JNI 的手机端 ASR 推理引擎：
 * - 离线高精度：`SenseVoiceSmall`（`OfflineRecognizer` + ITN）；
 * - 实时流式：`Streaming Zipformer`（`OnlineRecognizer` 增量解码）；
 * - 原生会话创建统一串行化，避免并发初始化 Ort::Env 引发 JNI 崩溃与内存峰值抖动。
 */
class SherpaOnnxSpeechProcessor(
    private val modelManager: LocalVoiceModelManager,
) : OnDeviceSpeechProcessor {

    companion object {
        // 300ms 16kHz 静音尾帧，复用于冲刷 Zipformer 延迟上下文（只读全零数组）
        private val TAIL_SILENCE_16K_300MS = FloatArray(4800)
    }

    private val nativeInitLock = Any()
    private val senseVoiceLock = Any()
    private val zipformerLock = Any()

    private val asrThreads: Int = Runtime.getRuntime().availableProcessors().coerceIn(2, 3)

    @Volatile
    private var cachedSenseVoicePath: String? = null
    private var cachedSenseVoice: OfflineRecognizer? = null

    @Volatile
    private var cachedZipformerPath: String? = null
    private var cachedZipformer: OnlineRecognizer? = null

    override fun resolveReadiness(): OnDeviceAsrReadiness =
        resolveOnDeviceAsrReadiness(modelManager)

    override suspend fun prewarmSenseVoice(asrDir: File) = withContext(Dispatchers.Default) {
        synchronized(senseVoiceLock) { getOrCreateSenseVoiceLocked(asrDir) }
        Unit
    }

    override suspend fun prewarmZipformer(asrDir: File) = withContext(Dispatchers.Default) {
        synchronized(zipformerLock) { getOrCreateZipformerLocked(asrDir) }
        Unit
    }

    override suspend fun transcribeSenseVoicePcm(
        asrDir: File,
        samples: FloatArray,
        sampleRate: Int,
    ): String? = withContext(Dispatchers.Default) {
        if (samples.isEmpty() || sampleRate <= 0) return@withContext null
        synchronized(senseVoiceLock) {
            val recognizer = getOrCreateSenseVoiceLocked(asrDir) ?: return@withContext null
            val stream = recognizer.createStream()
            try {
                stream.acceptWaveform(samples, sampleRate)
                recognizer.decode(stream)
                recognizer.getResult(stream).text.trim().takeIf { it.isNotBlank() }
            } finally {
                stream.release()
            }
        }
    }

    override suspend fun openZipformerSession(asrDir: File): OnDeviceStreamingAsrSession? =
        withContext(Dispatchers.Default) {
            var createdStream: OnlineStream? = null
            try {
                synchronized(zipformerLock) {
                    ensureActive()
                    val recognizer = getOrCreateZipformerLocked(asrDir) ?: return@withContext null
                    ensureActive()
                    val stream = recognizer.createStream()
                    createdStream = stream
                    ensureActive()
                    SherpaZipformerSession(recognizer, stream, zipformerLock).also {
                        createdStream = null
                    }
                }
            } catch (ce: CancellationException) {
                createdStream?.let { stream ->
                    synchronized(zipformerLock) {
                        runCatching { stream.release() }
                    }
                }
                throw ce
            }
        }

    override fun release() {
        synchronized(senseVoiceLock) {
            runCatching { cachedSenseVoice?.release() }
            cachedSenseVoice = null
            cachedSenseVoicePath = null
        }
        synchronized(zipformerLock) {
            runCatching { cachedZipformer?.release() }
            cachedZipformer = null
            cachedZipformerPath = null
        }
    }

    private fun getOrCreateSenseVoiceLocked(asrDir: File): OfflineRecognizer? {
        val dirPath = asrDir.absolutePath
        if (cachedSenseVoicePath == dirPath && cachedSenseVoice != null) {
            return cachedSenseVoice
        }
        return synchronized(nativeInitLock) {
            if (cachedSenseVoicePath == dirPath && cachedSenseVoice != null) {
                return@synchronized cachedSenseVoice
            }
            runCatching { cachedSenseVoice?.release() }
            cachedSenseVoice = null
            cachedSenseVoicePath = null

            val modelFile = findPreferredSenseVoiceModel(asrDir) ?: return@synchronized null
            val tokensFile = findFileByName(asrDir, "tokens.txt") ?: return@synchronized null

            val config = OfflineRecognizerConfig(
                modelConfig = OfflineModelConfig(
                    senseVoice = OfflineSenseVoiceModelConfig(
                        model = modelFile.absolutePath,
                        language = "auto",
                        useInverseTextNormalization = true,
                    ),
                    tokens = tokensFile.absolutePath,
                    numThreads = asrThreads,
                    debug = false,
                    provider = "cpu",
                ),
            )
            runCatching {
                OfflineRecognizer(assetManager = null, config = config).also {
                    cachedSenseVoice = it
                    cachedSenseVoicePath = dirPath
                }
            }.getOrNull()
        }
    }

    private fun getOrCreateZipformerLocked(asrDir: File): OnlineRecognizer? {
        val dirPath = asrDir.absolutePath
        if (cachedZipformerPath == dirPath && cachedZipformer != null) {
            return cachedZipformer
        }
        return synchronized(nativeInitLock) {
            if (cachedZipformerPath == dirPath && cachedZipformer != null) {
                return@synchronized cachedZipformer
            }
            runCatching { cachedZipformer?.release() }
            cachedZipformer = null
            cachedZipformerPath = null

            val encoder = findPreferredPrefixOnnx(asrDir, "encoder") ?: return@synchronized null
            val decoder = findPreferredPrefixOnnx(asrDir, "decoder") ?: return@synchronized null
            val joiner = findPreferredPrefixOnnx(asrDir, "joiner") ?: return@synchronized null
            val tokens = findFileByName(asrDir, "tokens.txt") ?: return@synchronized null

            val config = OnlineRecognizerConfig(
                modelConfig = OnlineModelConfig(
                    transducer = OnlineTransducerModelConfig(
                        encoder = encoder.absolutePath,
                        decoder = decoder.absolutePath,
                        joiner = joiner.absolutePath,
                    ),
                    tokens = tokens.absolutePath,
                    numThreads = asrThreads,
                    debug = false,
                    provider = "cpu",
                ),
                enableEndpoint = false,
                decodingMethod = "greedy_search",
            )
            runCatching {
                OnlineRecognizer(assetManager = null, config = config).also {
                    cachedZipformer = it
                    cachedZipformerPath = dirPath
                }
            }.getOrNull()
        }
    }

    private fun findPreferredSenseVoiceModel(dir: File): File? {
        val directInt8 = File(dir, "model.int8.onnx")
        if (directInt8.isFile) return directInt8
        val directFp32 = File(dir, "model.onnx")
        if (directFp32.isFile) return directFp32
        return dir.walkTopDown().firstOrNull { it.isFile && it.extension.equals("onnx", ignoreCase = true) }
    }

    private fun findPreferredPrefixOnnx(dir: File, prefix: String): File? {
        val all = dir.walkTopDown()
            .filter { it.isFile && it.name.startsWith(prefix) && it.extension.equals("onnx", ignoreCase = true) }
            .sortedBy { it.name }
            .toList()
        return all.firstOrNull { it.name.contains(".int8.") } ?: all.firstOrNull()
    }

    private fun findFileByName(dir: File, targetName: String): File? {
        val direct = File(dir, targetName)
        if (direct.isFile) return direct
        return dir.walkTopDown().firstOrNull { it.isFile && it.name == targetName }
    }

    private class SherpaZipformerSession(
        private val recognizer: OnlineRecognizer,
        private val stream: OnlineStream,
        private val lock: Any,
    ) : OnDeviceStreamingAsrSession {
        @Volatile
        private var released = false

        override fun acceptPcm(samples: FloatArray, sampleRate: Int): String = synchronized(lock) {
            if (released || samples.isEmpty() || sampleRate <= 0) return ""
            stream.acceptWaveform(samples, sampleRate)
            while (recognizer.isReady(stream)) {
                recognizer.decode(stream)
            }
            recognizer.getResult(stream).text.trim()
        }

        override fun finish(): String = synchronized(lock) {
            if (released) return ""
            // 补 300ms 静音尾帧冲刷 Zipformer 延迟上下文
            stream.acceptWaveform(TAIL_SILENCE_16K_300MS, 16_000)
            stream.inputFinished()
            while (recognizer.isReady(stream)) {
                recognizer.decode(stream)
            }
            val text = recognizer.getResult(stream).text.trim()
            recognizer.reset(stream)
            text
        }

        override fun reset() = synchronized(lock) {
            if (released) return
            recognizer.reset(stream)
        }

        override fun release() {
            synchronized(lock) {
                if (released) return
                released = true
                runCatching { stream.release() }
            }
        }
    }
}
