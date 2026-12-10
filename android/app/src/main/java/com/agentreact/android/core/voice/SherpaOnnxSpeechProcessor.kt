package com.agentreact.android.core.voice

import com.agentreact.android.core.network.AppPreferences
import com.k2fsa.sherpa.onnx.OfflineModelConfig
import com.k2fsa.sherpa.onnx.OfflineRecognizer
import com.k2fsa.sherpa.onnx.OfflineRecognizerConfig
import com.k2fsa.sherpa.onnx.OfflineSenseVoiceModelConfig
import com.k2fsa.sherpa.onnx.OfflineTts
import com.k2fsa.sherpa.onnx.OfflineTtsConfig
import com.k2fsa.sherpa.onnx.OfflineTtsModelConfig
import com.k2fsa.sherpa.onnx.OfflineTtsVitsModelConfig
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.withContext
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder

data class SynthesizedPcmAudio(
    val pcm16Bytes: ByteArray,
    val sampleRate: Int,
)

/**
 * 端侧离线语音推理端口契约（供 [com.agentreact.android.voice.VoiceCallController] 注入与单测替换）。
 */
interface OnDeviceSpeechProcessor {
    fun resolveReadiness(prefs: AppPreferences): OnDeviceVoiceReadiness
    suspend fun prewarm(asrDir: File?, ttsDir: File?) {}
    suspend fun transcribeWav(asrDir: File, wavBytes: ByteArray): String?
    suspend fun synthesizeClause(ttsDir: File, text: String, speed: Float): SynthesizedPcmAudio?
    suspend fun synthesizeClauseStreaming(
        ttsDir: File,
        text: String,
        speed: Float,
        isActive: () -> Boolean,
        onChunk: (SynthesizedPcmAudio) -> Unit,
    ) {
        if (!isActive()) return
        val full = synthesizeClause(ttsDir, text, speed) ?: return
        if (isActive() && full.pcm16Bytes.isNotEmpty()) {
            onChunk(full)
        }
    }

    fun release()
}

/**
 * 基于官方 `sherpa-onnx 1.13.8 (arm64-v8a)` 原生 JNI 的手机端离线推理引擎：
 * - ASR：加载 `SenseVoiceSmall`（`model.int8.onnx` + `tokens.txt`），启用逆文本正则化（ITN）；
 * - TTS：加载用户自有 Piper VITS `.onnx` 音色包（自动定位 `.onnx` / `tokens.txt` / `lexicon.txt` / `espeak-ng-data` / `dict`）；
 * - 支持通话启动时并行预热（消除首轮冷启动卡顿）、多核线程自适应（最高 4 核）与流式回调合成（支持毫秒级打断）。
 */
class SherpaOnnxSpeechProcessor(
    private val modelManager: LocalVoiceModelManager,
) : OnDeviceSpeechProcessor {

    private val asrLock = Any()
    private val ttsLock = Any()

    // 现代 8 核 ARM64 手机上 4 线程是 ONNX Runtime 推理速度与核间调度的最佳平衡点
    private val inferenceThreads: Int = Runtime.getRuntime().availableProcessors().coerceIn(2, 4)

    @Volatile
    private var cachedAsrPath: String? = null
    private var cachedRecognizer: OfflineRecognizer? = null

    @Volatile
    private var cachedTtsPath: String? = null
    private var cachedTts: OfflineTts? = null

    override fun resolveReadiness(prefs: AppPreferences): OnDeviceVoiceReadiness =
        resolveOnDeviceVoiceReadiness(prefs, modelManager)

    override suspend fun prewarm(asrDir: File?, ttsDir: File?) = coroutineScope {
        val asrJob = asrDir?.let { dir ->
            async(Dispatchers.Default) {
                synchronized(asrLock) { getOrCreateRecognizerLocked(dir) }
            }
        }
        val ttsJob = ttsDir?.let { dir ->
            async(Dispatchers.Default) {
                synchronized(ttsLock) { getOrCreateTtsLocked(dir) }
            }
        }
        asrJob?.await()
        ttsJob?.await()
        Unit
    }

    override suspend fun transcribeWav(asrDir: File, wavBytes: ByteArray): String? =
        withContext(Dispatchers.Default) {
            val (samples, sampleRate) = decodePcm16Wav(wavBytes) ?: return@withContext null
            if (samples.isEmpty()) return@withContext null

            synchronized(asrLock) {
                val recognizer = getOrCreateRecognizerLocked(asrDir) ?: return@withContext null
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

    override suspend fun synthesizeClause(
        ttsDir: File,
        text: String,
        speed: Float,
    ): SynthesizedPcmAudio? = withContext(Dispatchers.Default) {
        val cleaned = text.trim()
        if (cleaned.isEmpty()) return@withContext null

        synchronized(ttsLock) {
            val tts = getOrCreateTtsLocked(ttsDir) ?: return@withContext null
            val audio = tts.generate(
                text = cleaned,
                sid = 0,
                speed = speed.coerceIn(0.8f, 1.4f),
            )
            if (audio.samples.isEmpty() || audio.sampleRate <= 0) return@withContext null
            SynthesizedPcmAudio(
                pcm16Bytes = floatSamplesToPcm16Le(audio.samples),
                sampleRate = audio.sampleRate,
            )
        }
    }

    override suspend fun synthesizeClauseStreaming(
        ttsDir: File,
        text: String,
        speed: Float,
        isActive: () -> Boolean,
        onChunk: (SynthesizedPcmAudio) -> Unit,
    ) = withContext(Dispatchers.Default) {
        val cleaned = text.trim()
        if (cleaned.isEmpty() || !isActive()) return@withContext

        synchronized(ttsLock) {
            if (!isActive()) return@synchronized
            val tts = getOrCreateTtsLocked(ttsDir) ?: return@synchronized
            val sampleRate = tts.sampleRate().coerceAtLeast(8_000)
            var emittedViaCallback = false
            val audio = tts.generateWithCallback(
                text = cleaned,
                sid = 0,
                speed = speed.coerceIn(0.8f, 1.4f),
            ) { samples ->
                if (!isActive()) {
                    0
                } else {
                    if (samples.isNotEmpty()) {
                        emittedViaCallback = true
                        onChunk(
                            SynthesizedPcmAudio(
                                pcm16Bytes = floatSamplesToPcm16Le(samples),
                                sampleRate = sampleRate,
                            ),
                        )
                    }
                    1
                }
            }
            if (!emittedViaCallback && isActive() && audio.samples.isNotEmpty() && audio.sampleRate > 0) {
                onChunk(
                    SynthesizedPcmAudio(
                        pcm16Bytes = floatSamplesToPcm16Le(audio.samples),
                        sampleRate = audio.sampleRate,
                    ),
                )
            }
        }
    }

    override fun release() {
        synchronized(asrLock) {
            runCatching { cachedRecognizer?.release() }
            cachedRecognizer = null
            cachedAsrPath = null
        }
        synchronized(ttsLock) {
            runCatching { cachedTts?.release() }
            cachedTts = null
            cachedTtsPath = null
        }
    }

    private fun getOrCreateRecognizerLocked(asrDir: File): OfflineRecognizer? {
        val dirPath = asrDir.absolutePath
        if (cachedAsrPath == dirPath && cachedRecognizer != null) {
            return cachedRecognizer
        }
        runCatching { cachedRecognizer?.release() }
        cachedRecognizer = null
        cachedAsrPath = null

        val modelFile = findPreferredAsrModel(asrDir) ?: return null
        val tokensFile = findFileByName(asrDir, "tokens.txt") ?: return null

        val config = OfflineRecognizerConfig(
            modelConfig = OfflineModelConfig(
                senseVoice = OfflineSenseVoiceModelConfig(
                    model = modelFile.absolutePath,
                    language = "auto",
                    useInverseTextNormalization = true,
                ),
                tokens = tokensFile.absolutePath,
                numThreads = inferenceThreads,
                debug = false,
                provider = "cpu",
            ),
        )
        return runCatching {
            OfflineRecognizer(assetManager = null, config = config).also {
                cachedRecognizer = it
                cachedAsrPath = dirPath
            }
        }.getOrNull()
    }

    private fun getOrCreateTtsLocked(ttsDir: File): OfflineTts? {
        val dirPath = ttsDir.absolutePath
        if (cachedTtsPath == dirPath && cachedTts != null) {
            return cachedTts
        }
        runCatching { cachedTts?.release() }
        cachedTts = null
        cachedTtsPath = null

        val onnxFile = ttsDir.walkTopDown()
            .firstOrNull { it.isFile && it.extension.equals("onnx", ignoreCase = true) }
            ?: return null
        val tokensFile = findFileByName(ttsDir, "tokens.txt") ?: return null
        val lexiconFile = findFileByName(ttsDir, "lexicon.txt")
        val dataDir = findDirByName(ttsDir, "espeak-ng-data")
        val dictDir = findDirByName(ttsDir, "dict")

        val config = OfflineTtsConfig(
            model = OfflineTtsModelConfig(
                vits = OfflineTtsVitsModelConfig(
                    model = onnxFile.absolutePath,
                    lexicon = lexiconFile?.absolutePath.orEmpty(),
                    tokens = tokensFile.absolutePath,
                    dataDir = dataDir?.absolutePath.orEmpty(),
                    dictDir = dictDir?.absolutePath.orEmpty(),
                ),
                numThreads = inferenceThreads,
                debug = false,
                provider = "cpu",
            ),
            maxNumSentences = 1,
        )
        return runCatching {
            OfflineTts(assetManager = null, config = config).also {
                cachedTts = it
                cachedTtsPath = dirPath
            }
        }.getOrNull()
    }

    private fun findPreferredAsrModel(dir: File): File? {
        val int8 = File(dir, "model.int8.onnx")
        if (int8.isFile) return int8
        val full = File(dir, "model.onnx")
        if (full.isFile) return full
        return dir.walkTopDown().firstOrNull { it.isFile && it.extension.equals("onnx", ignoreCase = true) }
    }

    private fun findFileByName(dir: File, name: String): File? {
        val direct = File(dir, name)
        if (direct.isFile) return direct
        return dir.walkTopDown().firstOrNull { it.isFile && it.name == name }
    }

    private fun findDirByName(dir: File, name: String): File? {
        val direct = File(dir, name)
        if (direct.isDirectory) return direct
        return dir.walkTopDown().firstOrNull { it.isDirectory && it.name == name }
    }

    internal companion object {
        fun decodePcm16Wav(wavBytes: ByteArray): Pair<FloatArray, Int>? {
            if (wavBytes.size < 44) return null
            val header = ByteBuffer.wrap(wavBytes, 0, 44).order(ByteOrder.LITTLE_ENDIAN)
            val riff = String(wavBytes, 0, 4, Charsets.US_ASCII)
            if (riff != "RIFF") return null
            val sampleRate = header.getInt(24).coerceIn(8_000, 48_000)

            // 定位 "data" chunk（兼容标准 44 字节头及带额外 metadata chunk 的 WAV）
            var offset = 12
            var dataStart = 44
            var dataSize = wavBytes.size - 44
            while (offset + 8 <= wavBytes.size) {
                val chunkId = String(wavBytes, offset, 4, Charsets.US_ASCII)
                val chunkSize = ByteBuffer.wrap(wavBytes, offset + 4, 4)
                    .order(ByteOrder.LITTLE_ENDIAN)
                    .int
                    .coerceAtLeast(0)
                if (chunkId == "data") {
                    dataStart = offset + 8
                    dataSize = chunkSize.coerceAtMost(wavBytes.size - dataStart)
                    break
                }
                offset += 8 + chunkSize + (chunkSize and 1)
            }

            val sampleCount = dataSize / 2
            if (sampleCount <= 0) return null
            val samples = FloatArray(sampleCount)
            val pcmBuf = ByteBuffer.wrap(wavBytes, dataStart, sampleCount * 2).order(ByteOrder.LITTLE_ENDIAN)
            for (i in 0 until sampleCount) {
                samples[i] = pcmBuf.short / 32768.0f
            }
            return samples to sampleRate
        }

        fun floatSamplesToPcm16Le(samples: FloatArray): ByteArray {
            val out = ByteArray(samples.size * 2)
            val buf = ByteBuffer.wrap(out).order(ByteOrder.LITTLE_ENDIAN)
            for (sample in samples) {
                val clamped = (sample * 32767.0f).toInt().coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt())
                buf.putShort(clamped.toShort())
            }
            return out
        }
    }
}
