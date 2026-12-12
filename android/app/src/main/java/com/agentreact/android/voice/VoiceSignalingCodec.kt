package com.agentreact.android.voice

import com.agentreact.android.core.network.AppPreferences
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonPrimitive

/**
 * 语音全双工下行 JSON 信令帧模型（纯 JVM，供 [WsVoiceTransport] 与 [LiveKitVoiceTransport] 复用）。
 */
sealed interface VoiceSignalingMessage {
    val turnId: String?

    data class VadState(
        val speaking: Boolean,
        override val turnId: String? = null,
    ) : VoiceSignalingMessage

    data class TurnStart(
        override val turnId: String?,
    ) : VoiceSignalingMessage

    data class TranscriptPartial(
        override val turnId: String?,
        val text: String,
    ) : VoiceSignalingMessage

    data class Transcript(
        override val turnId: String?,
        val text: String,
    ) : VoiceSignalingMessage

    data class Token(
        override val turnId: String?,
        val content: String,
    ) : VoiceSignalingMessage

    data class AudioMeta(
        override val turnId: String?,
        val seq: Int,
        val mediaType: String,
    ) : VoiceSignalingMessage

    data class AudioAbort(
        override val turnId: String?,
    ) : VoiceSignalingMessage

    data class Error(
        override val turnId: String?,
        val message: String,
        val code: String? = null,
    ) : VoiceSignalingMessage

    data class Done(
        override val turnId: String?,
    ) : VoiceSignalingMessage
}

/**
 * 统一 `turn_id` 串帧门控（线程安全）：
 * - 在打断后开启 `suppressStaleUntilNextTurn`，丢弃旧轮次残余文本与音频帧，直到下一轮 `turn_start` / `session_ready` / `ready` 到来；
 * - 统一 `done` 帧的 `activeTurnId` 清零语义，消除 WS 与 LiveKit 传输层的行为漂移。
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
     * 处理 `turn_start` / `session_ready` / `ready`，若携带非空 `turn_id` 则锁定当前轮次并解除静音门控。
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
     * 统一 `done` 帧清零逻辑：仅在未携带 `turn_id` 或与当前活跃轮次匹配时释放 `activeTurnId`。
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
 * 统一封装 `session_start` / `speech_end` / `text_turn` / `interrupt` 构造与下行 JSON 事件解码。
 */
object VoiceSignalingCodec {
    private val defaultJson = Json { ignoreUnknownKeys = true }

    fun encodeSessionStart(
        threadId: String,
        prefs: AppPreferences,
        clientTts: Boolean,
        streamPcm: Boolean = true,
    ): JsonObject = buildJsonObject {
        put("type", JsonPrimitive("session_start"))
        put("thread_id", JsonPrimitive(threadId))
        put("asr_model_id", JsonPrimitive(prefs.selectedAsrId))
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

    fun decodeDownstream(
        rawJson: String,
        json: Json = defaultJson,
        defaultErrorMessage: String = "语音处理失败",
    ): VoiceSignalingMessage? {
        val obj = runCatching { json.decodeFromString<JsonObject>(rawJson) }.getOrNull() ?: return null
        val type = obj["type"]?.jsonPrimitive?.contentOrNull ?: return null
        val turnId = obj["turn_id"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }

        return when (type) {
            "vad_state" -> {
                val speaking = obj["speaking"]?.jsonPrimitive?.contentOrNull?.toBooleanStrictOrNull() ?: false
                VoiceSignalingMessage.VadState(speaking = speaking, turnId = turnId)
            }
            "turn_start", "session_ready", "ready" -> VoiceSignalingMessage.TurnStart(turnId = turnId)
            "transcript_partial" -> {
                val text = obj["text"]?.jsonPrimitive?.contentOrNull.orEmpty()
                VoiceSignalingMessage.TranscriptPartial(turnId = turnId, text = text)
            }
            "transcript" -> {
                val text = obj["text"]?.jsonPrimitive?.contentOrNull.orEmpty()
                VoiceSignalingMessage.Transcript(turnId = turnId, text = text)
            }
            "token" -> {
                val content = obj["content"]?.jsonPrimitive?.contentOrNull.orEmpty()
                VoiceSignalingMessage.Token(turnId = turnId, content = content)
            }
            "audio_meta" -> {
                val seq = obj["seq"]?.jsonPrimitive?.intOrNull ?: 0
                val mediaType = obj["media_type"]?.jsonPrimitive?.contentOrNull ?: "audio/mpeg"
                VoiceSignalingMessage.AudioMeta(turnId = turnId, seq = seq, mediaType = mediaType)
            }
            "audio_abort" -> VoiceSignalingMessage.AudioAbort(turnId = turnId)
            "error" -> {
                val msg = obj["message"]?.jsonPrimitive?.contentOrNull ?: defaultErrorMessage
                val code = obj["code"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }
                VoiceSignalingMessage.Error(turnId = turnId, message = msg, code = code)
            }
            "done" -> VoiceSignalingMessage.Done(turnId = turnId)
            else -> null
        }
    }
}
