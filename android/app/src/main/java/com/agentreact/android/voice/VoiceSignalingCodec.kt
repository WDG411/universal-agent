package com.agentreact.android.voice

import com.agentreact.android.core.audio.NativeAudioEngine
import com.agentreact.android.core.network.AppPreferences
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.floatOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull

/**
 * 语音全双工下行 DataChannel 信令事件模型（纯 JVM）：
 * 完整覆盖 10 种标准事件：
 * `session_ready`、`vad_state`、`transcript_partial`、`transcript_final`、
 * `soft_pause`、`hard_cancel`、`resume_playback`、`assistant_token`、`turn_done`、`error`。
 */
sealed interface VoiceSignalingMessage {
    val turnId: String?
    val seq: Long get() = 0L
    val timestampMs: Long get() = 0L

    data class SessionReady(
        val sessionId: String = "",
        val outputSampleRate: Int = NativeAudioEngine.DEFAULT_OUTPUT_SAMPLE_RATE,
        override val turnId: String? = null,
        override val seq: Long = 0L,
        override val timestampMs: Long = 0L,
    ) : VoiceSignalingMessage

    data class VadState(
        val speaking: Boolean,
        val amplitude: Float = 0f,
        val turnCompleteProb: Float = 0f,
        override val turnId: String? = null,
        override val seq: Long = 0L,
        override val timestampMs: Long = 0L,
    ) : VoiceSignalingMessage

    data class TurnStart(
        override val turnId: String?,
        override val seq: Long = 0L,
        override val timestampMs: Long = 0L,
    ) : VoiceSignalingMessage

    data class TranscriptPartial(
        override val turnId: String?,
        val text: String,
        override val seq: Long = 0L,
        override val timestampMs: Long = 0L,
    ) : VoiceSignalingMessage

    data class TranscriptFinal(
        override val turnId: String?,
        val text: String,
        override val seq: Long = 0L,
        override val timestampMs: Long = 0L,
    ) : VoiceSignalingMessage

    data class SoftPause(
        override val turnId: String?,
        val fadeOutMs: Int = NativeAudioEngine.DEFAULT_FADE_DURATION_MS,
        override val seq: Long = 0L,
        override val timestampMs: Long = 0L,
    ) : VoiceSignalingMessage

    data class HardCancel(
        override val turnId: String?,
        val reason: String = "",
        override val seq: Long = 0L,
        override val timestampMs: Long = 0L,
    ) : VoiceSignalingMessage

    data class ResumePlayback(
        override val turnId: String?,
        override val seq: Long = 0L,
        override val timestampMs: Long = 0L,
    ) : VoiceSignalingMessage

    data class AssistantToken(
        override val turnId: String?,
        val text: String,
        override val seq: Long = 0L,
        override val timestampMs: Long = 0L,
    ) : VoiceSignalingMessage

    data class TurnDone(
        override val turnId: String?,
        val ttfaMs: Int? = null,
        val e2eMs: Int? = null,
        override val seq: Long = 0L,
        override val timestampMs: Long = 0L,
    ) : VoiceSignalingMessage

    data class AudioMeta(
        override val turnId: String?,
        val seqNum: Int,
        val mediaType: String,
        override val seq: Long = 0L,
        override val timestampMs: Long = 0L,
    ) : VoiceSignalingMessage

    data class AudioAbort(
        override val turnId: String?,
        override val seq: Long = 0L,
        override val timestampMs: Long = 0L,
    ) : VoiceSignalingMessage

    data class Error(
        override val turnId: String?,
        val message: String,
        val code: String? = null,
        override val seq: Long = 0L,
        override val timestampMs: Long = 0L,
    ) : VoiceSignalingMessage
}

/**
 * 统一 `turn_id` 串帧门控（线程安全）：
 * - 在打断后开启 `suppressStaleUntilNextTurn`，丢弃旧轮次残余文本与音频帧，直到下一轮开始；
 * - 统一 `turn_done` 帧的 `activeTurnId` 清零语义。
 */
class VoiceTurnGate {
    private val lock = Any()
    private var activeTurnId: String? = null
    private var suppressStaleUntilNextTurn: Boolean = false

    fun reset() = synchronized(lock) {
        activeTurnId = null
        suppressStaleUntilNextTurn = false
    }

    fun beginNewTurn() = synchronized(lock) {
        activeTurnId = null
        suppressStaleUntilNextTurn = false
    }

    fun interrupt() = synchronized(lock) {
        activeTurnId = null
        suppressStaleUntilNextTurn = true
    }

    /**
     * 处理新轮次开始信号，若携带非空 `turn_id` 则锁定当前轮次并解除静音门控。
     * @return 是否成功切换到有效 `turn_id`。
     */
    fun onTurnStart(incomingTurnId: String?): Boolean = synchronized(lock) {
        if (incomingTurnId.isNullOrBlank()) return@synchronized false
        activeTurnId = incomingTurnId
        suppressStaleUntilNextTurn = false
        true
    }

    /**
     * 判断指定 `incomingTurnId` 的帧是否应被丢弃（不修改状态，适用于二进制音频帧过滤）。
     */
    fun shouldDrop(incomingTurnId: String?): Boolean = synchronized(lock) {
        if (suppressStaleUntilNextTurn) return@synchronized true
        val current = activeTurnId
        current != null && !incomingTurnId.isNullOrBlank() && incomingTurnId != current
    }

    /**
     * 门控校验并接纳下行信令帧：
     * - 若命中陈旧轮次或打断门控则返回 `false`；
     * - 若当前尚未锁定 `activeTurnId` 且帧内携带非空 `turn_id`，则顺带绑定。
     */
    fun acceptIncoming(incomingTurnId: String?): Boolean = synchronized(lock) {
        if (suppressStaleUntilNextTurn) return@synchronized false
        val current = activeTurnId
        if (current != null && !incomingTurnId.isNullOrBlank() && incomingTurnId != current) {
            return@synchronized false
        }
        if (current == null && !incomingTurnId.isNullOrBlank()) {
            activeTurnId = incomingTurnId
        }
        true
    }

    /**
     * 统一 `turn_done` 帧清零逻辑：仅在未携带 `turn_id` 或与当前活跃轮次匹配时释放 `activeTurnId`。
     */
    fun onDone(incomingTurnId: String?) = synchronized(lock) {
        if (incomingTurnId.isNullOrBlank() || incomingTurnId == activeTurnId) {
            activeTurnId = null
        }
    }

    fun currentTurnId(): String? = synchronized(lock) { activeTurnId }
}

/**
 * 纯 JVM 语音信令编解码器：
 * - 支持上行控制帧构造（`session_start` / `speech_end` / `text_turn` / `interrupt`）；
 * - 支持全部 10 种标准 DataChannel 事件的规范编码与多形态 JSON 解码（Proto3 oneof、`{type, payload}`、扁平 JSON）。
 */
object VoiceSignalingCodec {
    private val defaultJson = Json { ignoreUnknownKeys = true }

    private val ONEOF_EVENT_KEYS = listOf(
        "session_ready",
        "vad_state",
        "transcript_partial",
        "transcript_final",
        "soft_pause",
        "hard_cancel",
        "resume_playback",
        "assistant_token",
        "turn_done",
        "error",
    )

    fun encodeSessionStart(
        threadId: String,
        prefs: AppPreferences,
        clientTts: Boolean,
        streamPcm: Boolean = true,
    ): JsonObject = buildJsonObject {
        put("type", JsonPrimitive("session_start"))
        put("thread_id", JsonPrimitive(threadId))
        put("asr_model_id", JsonPrimitive(prefs.selectedAsrId))
        put("asr_mode", JsonPrimitive(prefs.serverAsrMode.wireValue))
        if (prefs.selectedVoiceIsSystem) {
            put("system_model_id", JsonPrimitive(prefs.selectedVoiceId))
            put("voice_id", JsonNull)
        } else {
            put("voice_id", JsonPrimitive(prefs.selectedVoiceId))
            put("system_model_id", JsonNull)
        }
        put("speed", JsonPrimitive(prefs.speechSpeed.toDouble()))
        if (streamPcm) {
            put("stream_pcm", JsonPrimitive(true))
        }
        put("client_tts", JsonPrimitive(clientTts))
        put(
            "kb_ids",
            buildJsonArray {
                prefs.mountedKbIds.forEach { add(JsonPrimitive(it)) }
            },
        )
        val filteredModels = prefs.selectedModels.filterValues { it.isNotBlank() }
        if (filteredModels.isNotEmpty() || !streamPcm) {
            put(
                "models",
                buildJsonObject {
                    filteredModels.forEach { (role, modelId) ->
                        put(role, JsonPrimitive(modelId))
                    }
                },
            )
        }
    }

    fun encodeSpeechEnd(): JsonObject = buildJsonObject {
        put("type", JsonPrimitive("speech_end"))
    }

    fun encodeTextTurn(text: String): JsonObject = buildJsonObject {
        put("type", JsonPrimitive("text_turn"))
        put("text", JsonPrimitive(text))
    }

    fun encodeInterrupt(): JsonObject = buildJsonObject {
        put("type", JsonPrimitive("interrupt"))
    }

    /**
     * 将 10 种标准 DataChannel 事件编码为规范 Proto3 JSON oneof 格式。
     */
    fun encodeDownstream(event: VoiceSignalingMessage): JsonObject = buildJsonObject {
        put("seq", JsonPrimitive(event.seq))
        put("timestamp_ms", JsonPrimitive(event.timestampMs))
        when (event) {
            is VoiceSignalingMessage.SessionReady -> {
                put(
                    "session_ready",
                    buildJsonObject {
                        put("session_id", JsonPrimitive(event.sessionId))
                        put("output_sample_rate", JsonPrimitive(event.outputSampleRate))
                        event.turnId?.let { put("turn_id", JsonPrimitive(it)) }
                    },
                )
            }
            is VoiceSignalingMessage.VadState -> {
                put(
                    "vad_state",
                    buildJsonObject {
                        put("speaking", JsonPrimitive(event.speaking))
                        put("amplitude", JsonPrimitive(event.amplitude))
                        put("turn_complete_prob", JsonPrimitive(event.turnCompleteProb))
                    },
                )
            }
            is VoiceSignalingMessage.TranscriptPartial -> {
                put(
                    "transcript_partial",
                    buildJsonObject {
                        put("turn_id", JsonPrimitive(event.turnId.orEmpty()))
                        put("text", JsonPrimitive(event.text))
                    },
                )
            }
            is VoiceSignalingMessage.TranscriptFinal -> {
                put(
                    "transcript_final",
                    buildJsonObject {
                        put("turn_id", JsonPrimitive(event.turnId.orEmpty()))
                        put("text", JsonPrimitive(event.text))
                    },
                )
            }
            is VoiceSignalingMessage.SoftPause -> {
                put(
                    "soft_pause",
                    buildJsonObject {
                        put("turn_id", JsonPrimitive(event.turnId.orEmpty()))
                        put("fade_out_ms", JsonPrimitive(event.fadeOutMs))
                    },
                )
            }
            is VoiceSignalingMessage.HardCancel -> {
                put(
                    "hard_cancel",
                    buildJsonObject {
                        put("turn_id", JsonPrimitive(event.turnId.orEmpty()))
                        put("reason", JsonPrimitive(event.reason))
                    },
                )
            }
            is VoiceSignalingMessage.ResumePlayback -> {
                put(
                    "resume_playback",
                    buildJsonObject {
                        put("turn_id", JsonPrimitive(event.turnId.orEmpty()))
                    },
                )
            }
            is VoiceSignalingMessage.AssistantToken -> {
                put(
                    "assistant_token",
                    buildJsonObject {
                        put("turn_id", JsonPrimitive(event.turnId.orEmpty()))
                        put("text", JsonPrimitive(event.text))
                    },
                )
            }
            is VoiceSignalingMessage.TurnDone -> {
                put(
                    "turn_done",
                    buildJsonObject {
                        put("turn_id", JsonPrimitive(event.turnId.orEmpty()))
                        put("ttfa_ms", JsonPrimitive(event.ttfaMs ?: 0))
                        put("e2e_ms", JsonPrimitive(event.e2eMs ?: 0))
                    },
                )
            }
            is VoiceSignalingMessage.Error -> {
                put(
                    "error",
                    buildJsonObject {
                        put("code", JsonPrimitive(event.code.orEmpty()))
                        put("message", JsonPrimitive(event.message))
                        event.turnId?.let { put("turn_id", JsonPrimitive(it)) }
                    },
                )
            }
            is VoiceSignalingMessage.TurnStart -> {
                put("type", JsonPrimitive("turn_start"))
                event.turnId?.let { put("turn_id", JsonPrimitive(it)) }
            }
            is VoiceSignalingMessage.AudioMeta -> {
                put("type", JsonPrimitive("audio_meta"))
                event.turnId?.let { put("turn_id", JsonPrimitive(it)) }
                put("seq", JsonPrimitive(event.seqNum))
                put("media_type", JsonPrimitive(event.mediaType))
            }
            is VoiceSignalingMessage.AudioAbort -> {
                put("type", JsonPrimitive("audio_abort"))
                event.turnId?.let { put("turn_id", JsonPrimitive(it)) }
            }
        }
    }

    fun decodeDownstream(
        rawJson: String,
        json: Json = defaultJson,
        defaultErrorMessage: String = "语音处理失败",
    ): VoiceSignalingMessage? {
        val root = runCatching { json.decodeFromString<JsonObject>(rawJson) }.getOrNull() ?: return null
        val seq = root["seq"]?.jsonPrimitive?.longOrNull ?: 0L
        val timestampMs = root["timestamp_ms"]?.jsonPrimitive?.longOrNull ?: 0L

        val (type, payload) = resolveTypeAndPayload(root) ?: return null
        val turnId = payload["turn_id"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }
            ?: root["turn_id"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }

        return when (type) {
            "session_ready" -> {
                val sessionId = payload["session_id"]?.jsonPrimitive?.contentOrNull.orEmpty()
                val sampleRate = payload["output_sample_rate"]?.jsonPrimitive?.intOrNull
                    ?: NativeAudioEngine.DEFAULT_OUTPUT_SAMPLE_RATE
                VoiceSignalingMessage.SessionReady(
                    sessionId = sessionId,
                    outputSampleRate = sampleRate,
                    turnId = turnId,
                    seq = seq,
                    timestampMs = timestampMs,
                )
            }
            "vad_state" -> {
                val speaking = payload["speaking"]?.jsonPrimitive?.booleanOrNull
                    ?: payload["speaking"]?.jsonPrimitive?.contentOrNull?.toBooleanStrictOrNull()
                    ?: false
                val amplitude = payload["amplitude"]?.jsonPrimitive?.floatOrNull ?: 0f
                val turnCompleteProb = payload["turn_complete_prob"]?.jsonPrimitive?.floatOrNull ?: 0f
                VoiceSignalingMessage.VadState(
                    speaking = speaking,
                    amplitude = amplitude,
                    turnCompleteProb = turnCompleteProb,
                    turnId = turnId,
                    seq = seq,
                    timestampMs = timestampMs,
                )
            }
            "turn_start", "ready" -> VoiceSignalingMessage.TurnStart(
                turnId = turnId,
                seq = seq,
                timestampMs = timestampMs,
            )
            "transcript_partial" -> {
                val text = payload["text"]?.jsonPrimitive?.contentOrNull.orEmpty()
                VoiceSignalingMessage.TranscriptPartial(
                    turnId = turnId,
                    text = text,
                    seq = seq,
                    timestampMs = timestampMs,
                )
            }
            "transcript_final", "transcript" -> {
                val text = payload["text"]?.jsonPrimitive?.contentOrNull.orEmpty()
                VoiceSignalingMessage.TranscriptFinal(
                    turnId = turnId,
                    text = text,
                    seq = seq,
                    timestampMs = timestampMs,
                )
            }
            "soft_pause" -> {
                val fadeOutMs = payload["fade_out_ms"]?.jsonPrimitive?.intOrNull
                    ?: NativeAudioEngine.DEFAULT_FADE_DURATION_MS
                VoiceSignalingMessage.SoftPause(
                    turnId = turnId,
                    fadeOutMs = fadeOutMs,
                    seq = seq,
                    timestampMs = timestampMs,
                )
            }
            "hard_cancel" -> {
                val reason = payload["reason"]?.jsonPrimitive?.contentOrNull.orEmpty()
                VoiceSignalingMessage.HardCancel(
                    turnId = turnId,
                    reason = reason,
                    seq = seq,
                    timestampMs = timestampMs,
                )
            }
            "resume_playback" -> VoiceSignalingMessage.ResumePlayback(
                turnId = turnId,
                seq = seq,
                timestampMs = timestampMs,
            )
            "assistant_token", "token" -> {
                val text = payload["text"]?.jsonPrimitive?.contentOrNull
                    ?: payload["content"]?.jsonPrimitive?.contentOrNull
                    ?: ""
                VoiceSignalingMessage.AssistantToken(
                    turnId = turnId,
                    text = text,
                    seq = seq,
                    timestampMs = timestampMs,
                )
            }
            "turn_done", "done" -> {
                val ttfaMs = payload["ttfa_ms"]?.jsonPrimitive?.intOrNull
                val e2eMs = payload["e2e_ms"]?.jsonPrimitive?.intOrNull
                VoiceSignalingMessage.TurnDone(
                    turnId = turnId,
                    ttfaMs = ttfaMs,
                    e2eMs = e2eMs,
                    seq = seq,
                    timestampMs = timestampMs,
                )
            }
            "audio_meta" -> {
                val seqNum = payload["seq"]?.jsonPrimitive?.intOrNull ?: 0
                val mediaType = payload["media_type"]?.jsonPrimitive?.contentOrNull ?: "audio/mpeg"
                VoiceSignalingMessage.AudioMeta(
                    turnId = turnId,
                    seqNum = seqNum,
                    mediaType = mediaType,
                    seq = seq,
                    timestampMs = timestampMs,
                )
            }
            "audio_abort" -> VoiceSignalingMessage.AudioAbort(
                turnId = turnId,
                seq = seq,
                timestampMs = timestampMs,
            )
            "error" -> {
                val msg = payload["message"]?.jsonPrimitive?.contentOrNull ?: defaultErrorMessage
                val code = payload["code"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }
                VoiceSignalingMessage.Error(
                    turnId = turnId,
                    message = msg,
                    code = code,
                    seq = seq,
                    timestampMs = timestampMs,
                )
            }
            else -> null
        }
    }

    private fun resolveTypeAndPayload(root: JsonObject): Pair<String, JsonObject>? {
        // 1. 显式 type 字段（支持 { type, payload: {...} } 与扁平对象）
        val explicitType = root["type"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }
        if (explicitType != null) {
            val nestedPayload = runCatching { root["payload"]?.jsonObject }.getOrNull()
            return explicitType to (nestedPayload ?: root)
        }

        // 2. Proto3 JSON oneof：{ seq, timestamp_ms, <event_name>: { ... } }
        for (key in ONEOF_EVENT_KEYS) {
            val element = root[key] ?: continue
            val nested = runCatching { element.jsonObject }.getOrNull() ?: return null
            return key to nested
        }

        return null
    }
}
