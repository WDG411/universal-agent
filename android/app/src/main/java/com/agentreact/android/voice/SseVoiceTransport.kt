package com.agentreact.android.voice

import android.util.Base64
import com.agentreact.android.core.network.AgentApiClient
import com.agentreact.android.core.network.VoiceBargeInResponse
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.Call

class SseVoiceTransport(
    private val api: AgentApiClient,
) : VoiceTransport {

    override val transportLabel: String = "HTTP/2 SSE"

    @Volatile
    private var activeCall: Call? = null

    override fun streamTurn(request: VoiceTurnRequest): Flow<VoiceTransportEvent> = callbackFlow {
        cancelActiveTurn()

        val job = launch(Dispatchers.IO) {
            var currentCall: Call? = null
            try {
                api.executeAuthorized(
                    onCallCreated = { call ->
                        currentCall = call
                        activeCall = call
                    },
                ) {
                    api.buildVoiceChatStreamRequest(
                        threadId = request.threadId,
                        asrModelId = request.asrModelId,
                        voiceId = request.voiceId,
                        systemModelId = request.systemModelId,
                        speed = request.speed,
                        kbIds = request.kbIds,
                        wavBytes = request.wavBytes,
                        text = request.preTranscribedText,
                    )
                }.use { resp ->
                    if (!resp.isSuccessful) {
                        trySend(VoiceTransportEvent.Error("语音服务返回 HTTP ${resp.code}"))
                        trySend(VoiceTransportEvent.Done)
                        return@use
                    }
                    val source = resp.body?.source() ?: run {
                        trySend(VoiceTransportEvent.Error("服务端未返回事件流"))
                        trySend(VoiceTransportEvent.Done)
                        return@use
                    }
                    var eventName = ""
                    val dataBuilder = StringBuilder()

                    while (!source.exhausted()) {
                        val line = source.readUtf8Line() ?: break
                        if (line.isEmpty()) {
                            if (eventName.isNotEmpty() || dataBuilder.isNotEmpty()) {
                                dispatchSseFrame(eventName, dataBuilder.toString(), ::trySend)
                                eventName = ""
                                dataBuilder.clear()
                            }
                            continue
                        }
                        when {
                            line.startsWith("event:") -> eventName = line.removePrefix("event:").trim()
                            line.startsWith("data:") -> {
                                if (dataBuilder.isNotEmpty()) dataBuilder.append('\n')
                                dataBuilder.append(line.removePrefix("data:").trim())
                            }
                        }
                    }
                    if (eventName.isNotEmpty() || dataBuilder.isNotEmpty()) {
                        dispatchSseFrame(eventName, dataBuilder.toString(), ::trySend)
                    }
                }
            } catch (exc: Exception) {
                if (currentCall?.isCanceled() != true) {
                    trySend(VoiceTransportEvent.Error(exc.message ?: "语音连接异常"))
                    trySend(VoiceTransportEvent.Done)
                }
            } finally {
                if (activeCall === currentCall) activeCall = null
                close()
            }
        }

        awaitClose {
            activeCall?.cancel()
            job.cancel()
        }
    }

    override suspend fun evaluateBargeIn(
        asrModelId: String,
        wavBytes: ByteArray,
        speakingContext: String,
    ): VoiceBargeInResponse {
        return api.evaluateBargeIn(asrModelId, wavBytes, speakingContext)
    }

    override fun cancelActiveTurn() {
        activeCall?.cancel()
        activeCall = null
    }

    private fun dispatchSseFrame(
        event: String,
        rawData: String,
        emit: (VoiceTransportEvent) -> Any,
    ) {
        val obj = runCatching { api.json.decodeFromString<JsonObject>(rawData) }.getOrNull()
        when (event) {
            "transcript" -> {
                val text = obj?.get("text")?.jsonPrimitive?.contentOrNull.orEmpty()
                if (text.isNotBlank()) emit(VoiceTransportEvent.Transcript(text))
            }
            "token" -> {
                val content = obj?.get("content")?.jsonPrimitive?.contentOrNull.orEmpty()
                if (content.isNotEmpty()) emit(VoiceTransportEvent.AssistantToken(content))
            }
            "audio_chunk" -> {
                val b64 = obj?.get("audio_b64")?.jsonPrimitive?.contentOrNull ?: return
                val seq = obj["seq"]?.jsonPrimitive?.intOrNull ?: 0
                val mediaType = obj["media_type"]?.jsonPrimitive?.contentOrNull ?: "audio/mpeg"
                val bytes = Base64.decode(b64, Base64.DEFAULT)
                emit(VoiceTransportEvent.AudioChunk(seq, mediaType, bytes))
            }
            "audio_abort" -> emit(VoiceTransportEvent.AudioAbort)
            "compliance_violation" -> {
                emit(VoiceTransportEvent.AudioAbort)
                emit(VoiceTransportEvent.Error("当前回复触发内容安全策略已中止播报"))
            }
            "audio_error", "error" -> {
                val msg = obj?.get("message")?.jsonPrimitive?.contentOrNull ?: "语音合成失败"
                emit(VoiceTransportEvent.Error(msg))
            }
            "done" -> emit(VoiceTransportEvent.Done)
        }
    }
}
