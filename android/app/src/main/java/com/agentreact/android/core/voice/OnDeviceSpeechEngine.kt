package com.agentreact.android.core.voice

import com.agentreact.android.core.network.AppPreferences
import java.io.File

/**
 * 检测客户端是否已链接官方 `sherpa-onnx` Android AAR 原生推理引擎。
 * 未打包原生 AAR 时返回 false，通话链路自动回退至服务端推理，保证零崩溃平滑过渡。
 */
object OnDeviceSpeechRuntime {
    val isLinked: Boolean by lazy {
        runCatching {
            Class.forName("com.k2fsa.sherpa.onnx.OfflineRecognizer")
            Class.forName("com.k2fsa.sherpa.onnx.OfflineTts")
            true
        }.getOrDefault(false)
    }
}

/**
 * 端侧语音推理可用性判定：
 * - 端侧 ASR 需要：用户开启 `preferLocalAsr` + 原生 AAR 已链接 + SenseVoiceSmall 已下载；
 * - 端侧 TTS 需要：用户开启 `preferLocalTts` + 原生 AAR 已链接 + 当前选用非系统私有 ONNX 音色且该音色已下载到本地。
 */
data class OnDeviceVoiceReadiness(
    val useLocalAsr: Boolean,
    val useLocalTts: Boolean,
    val asrDir: File?,
    val ttsDir: File?,
)

fun resolveOnDeviceVoiceReadiness(
    prefs: AppPreferences,
    modelManager: LocalVoiceModelManager,
): OnDeviceVoiceReadiness {
    if (!OnDeviceSpeechRuntime.isLinked) {
        return OnDeviceVoiceReadiness(
            useLocalAsr = false,
            useLocalTts = false,
            asrDir = null,
            ttsDir = null,
        )
    }
    val asrDir = if (prefs.preferLocalAsr) modelManager.resolveReadyAsrDir() else null
    val ttsDir = if (prefs.preferLocalTts && !prefs.selectedVoiceIsSystem) {
        modelManager.resolveReadyVoiceDir(prefs.selectedVoiceId)
    } else {
        null
    }
    return OnDeviceVoiceReadiness(
        useLocalAsr = asrDir != null,
        useLocalTts = ttsDir != null,
        asrDir = asrDir,
        ttsDir = ttsDir,
    )
}

/**
 * 针对端侧 CPU 推理优化的流式断句器：
 * 在开启 `client_tts=true` 后，将服务端下发的 `assistant_token` 增量文本切分为更紧凑的短句，
 * 显著降低首字出声延迟（TTFA）并避免长句在手机端整句阻塞合成。
 */
class OnDeviceSentenceChunker {
    companion object {
        private val CODE_BLOCK_RE = Regex("```[\\s\\S]*?```")
        private val SOURCE_LINK_RE = Regex("\\[[^\\]\\n]+]\\(#source-[^)]+\\)")
        private val MD_LINK_RE = Regex("!?\\[([^\\]\\n]+)]\\([^)]+\\)")
        private val MD_PREFIX_RE = Regex("(?m)^[ \\t]{0,3}(?:#{1,6}[ \\t]+|>[ \\t]?|[*+-][ \\t]+)")
        private val SENTENCE_END_RE = Regex("[。！？!?；;\\n]|\\.(?=\\s)")
        private val FIRST_CLAUSE_RE = Regex("[，,、：:。！？!?；;\\n]|\\.(?=\\s)")
        private val WHITESPACE_RE = Regex("\\s+")

        private const val FIRST_CLAUSE_MIN_CHARS = 4
        private const val FIRST_CLAUSE_HARD_CHARS = 12
        private const val NEXT_SENTENCE_MIN_CHARS = 8
        private const val NEXT_COMMA_SPLIT_MIN_CHARS = 16
        private const val MAX_CHUNK_CHARS = 42
    }

    private var full = StringBuilder()
    private var cursor = 0
    private var emittedCount = 0

    fun feed(delta: String): List<String> {
        if (delta.isEmpty()) return emptyList()
        full.append(delta)
        return extract(flush = false)
    }

    fun flush(): List<String> = extract(flush = true)

    fun reset() {
        full = StringBuilder()
        cursor = 0
        emittedCount = 0
    }

    private fun extract(flush: Boolean): List<String> {
        val text = full.toString()
        if (!flush && countTripleBackticks(text) % 2 == 1) {
            return emptyList()
        }
        val tailPart = text.substring(cursor)
        val normalizedTail = if (tailPart.contains("```")) {
            val replaced = CODE_BLOCK_RE.replace(tailPart, " 代码见文字回复。")
            full = StringBuilder(text.substring(0, cursor) + replaced)
            replaced
        } else {
            tailPart
        }
        if (normalizedTail.isEmpty()) return emptyList()

        val sentences = mutableListOf<String>()
        var consumed = 0

        while (true) {
            val slice = normalizedTail.substring(consumed)
            if (slice.isEmpty()) break

            if (emittedCount == 0) {
                val m = FIRST_CLAUSE_RE.find(slice)
                if (m != null && m.range.last + 1 <= FIRST_CLAUSE_HARD_CHARS + 4) {
                    val endIdx = m.range.last + 1
                    val cleaned = cleanSpoken(slice.substring(0, endIdx))
                    if (hasSpokenChars(cleaned) && (cleaned.length >= FIRST_CLAUSE_MIN_CHARS || flush)) {
                        sentences.add(cleaned)
                        emittedCount += 1
                        consumed += endIdx
                        continue
                    }
                }
                if (!flush && slice.length >= FIRST_CLAUSE_HARD_CHARS) {
                    val cleaned = cleanSpoken(slice.substring(0, FIRST_CLAUSE_HARD_CHARS))
                    if (hasSpokenChars(cleaned)) {
                        sentences.add(cleaned)
                        emittedCount += 1
                    }
                    consumed += FIRST_CLAUSE_HARD_CHARS
                    continue
                }
            } else {
                val m = SENTENCE_END_RE.find(slice)
                if (m != null) {
                    val endIdx = m.range.last + 1
                    val cleaned = cleanSpoken(slice.substring(0, endIdx))
                    if (hasSpokenChars(cleaned) && (cleaned.length >= NEXT_SENTENCE_MIN_CHARS || flush)) {
                        sentences.add(cleaned)
                        emittedCount += 1
                        consumed += endIdx
                        continue
                    }
                }
                // 端侧 CPU 遇到较长从句时提前在逗号/顿号处切分，避免整句合成卡顿
                if (slice.length >= NEXT_COMMA_SPLIT_MIN_CHARS) {
                    val commaMatch = FIRST_CLAUSE_RE.find(slice, startIndex = NEXT_COMMA_SPLIT_MIN_CHARS - 4)
                    if (commaMatch != null && commaMatch.range.last + 1 <= MAX_CHUNK_CHARS) {
                        val endIdx = commaMatch.range.last + 1
                        val cleaned = cleanSpoken(slice.substring(0, endIdx))
                        if (hasSpokenChars(cleaned)) {
                            sentences.add(cleaned)
                            emittedCount += 1
                            consumed += endIdx
                            continue
                        }
                    }
                }
                if (!flush && slice.length >= MAX_CHUNK_CHARS) {
                    val cleaned = cleanSpoken(slice.substring(0, MAX_CHUNK_CHARS))
                    if (hasSpokenChars(cleaned)) {
                        sentences.add(cleaned)
                        emittedCount += 1
                    }
                    consumed += MAX_CHUNK_CHARS
                    continue
                }
            }
            break
        }

        if (flush && consumed < normalizedTail.length) {
            val tail = cleanSpoken(normalizedTail.substring(consumed))
            if (hasSpokenChars(tail)) {
                sentences.add(tail)
                emittedCount += 1
            }
            consumed = normalizedTail.length
        }

        cursor += consumed
        return sentences
    }

    private fun countTripleBackticks(s: String): Int {
        var idx = 0
        var count = 0
        while (true) {
            val found = s.indexOf("```", idx)
            if (found < 0) return count
            count += 1
            idx = found + 3
        }
    }

    private fun hasSpokenChars(s: String): Boolean = s.any { it.isLetterOrDigit() }

    private fun cleanSpoken(raw: String): String {
        var cleaned = CODE_BLOCK_RE.replace(raw, " 代码见文字回复。 ")
        cleaned = SOURCE_LINK_RE.replace(cleaned, "")
        cleaned = MD_LINK_RE.replace(cleaned, "$1")
        cleaned = MD_PREFIX_RE.replace(cleaned, "")
        cleaned = cleaned.replace("**", "").replace("*", "").replace("`", "").replace("~", "")
        return WHITESPACE_RE.replace(cleaned.trim(), " ")
    }
}
