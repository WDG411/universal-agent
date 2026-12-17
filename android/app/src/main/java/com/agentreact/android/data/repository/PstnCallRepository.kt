package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.PstnBluetoothPairRequest
import com.agentreact.android.core.network.PstnCallPrepareRequest
import com.agentreact.android.core.network.PstnCallProposalResponse
import com.agentreact.android.core.network.PstnCallRecord
import com.agentreact.android.core.network.PstnCallReplayResponse
import com.agentreact.android.core.network.PstnCallStartRequest
import com.agentreact.android.core.network.PstnCallStartResponse
import com.agentreact.android.core.network.PstnCallTemplate
import com.agentreact.android.core.network.PstnContact
import com.agentreact.android.core.network.PstnContactSaveRequest
import com.agentreact.android.core.network.PstnDeleteIdRequest
import com.agentreact.android.core.network.PstnDriverStatus
import com.agentreact.android.core.network.PstnDtmfRequest
import com.agentreact.android.core.network.PstnHangupRequest
import com.agentreact.android.core.network.PstnPersona
import com.agentreact.android.core.network.PstnPersonaSaveRequest
import com.agentreact.android.core.network.PstnStatusResponse
import com.agentreact.android.core.network.PstnTakeoverRequest
import com.agentreact.android.core.network.PstnTemplateSaveRequest
import com.agentreact.android.core.network.PstnWhisperRequest
import com.agentreact.android.core.network.VoiceTranscribeRequest
import com.agentreact.android.core.network.VoiceTranscribeResponse
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive
import java.io.IOException

/**
 * AI 代打电话领域仓储（/api/pstn 接口族）：
 * - 当后端切回 `main` 基线返回 `404` 时执行静默特性降级（`featureSupported = false`），绝不影响正常聊天与 1v1 语音。
 */
class PstnCallRepository(
    private val transport: AuthorizedHttpTransport,
) {
    suspend fun fetchStatus(): PstnStatusResponse = try {
        transport.getJson<PstnStatusResponse>("/pstn/status").copy(featureSupported = true)
    } catch (err: IOException) {
        val msg = err.message.orEmpty()
        if (msg.contains("HTTP 404")) {
            PstnStatusResponse(
                available = false,
                detail = "当前后端基线未启用代打电话模块",
                featureSupported = false,
            )
        } else {
            PstnStatusResponse(
                available = false,
                detail = extractErrorMessage(err),
                featureSupported = true,
            )
        }
    }

    suspend fun fetchPersona(): PstnPersona = try {
        transport.getJson<PstnPersona>("/pstn/persona")
    } catch (err: IOException) {
        if (err.message.orEmpty().contains("HTTP 404")) {
            PstnPersona()
        } else {
            throw IOException(extractErrorMessage(err), err)
        }
    }

    suspend fun listPersonas(): List<PstnPersona> = try {
        transport.getJson<List<PstnPersona>>("/pstn/personas")
    } catch (err: IOException) {
        if (err.message.orEmpty().contains("HTTP 404")) emptyList()
        else throw IOException(extractErrorMessage(err), err)
    }

    suspend fun savePersona(request: PstnPersonaSaveRequest): PstnPersona = try {
        transport.postJson<PstnPersonaSaveRequest, PstnPersona>(
            path = "/pstn/personas",
            body = request,
        )
    } catch (err: IOException) {
        if (err.message.orEmpty().contains("HTTP 404")) {
            transport.postJson<PstnPersonaSaveRequest, PstnPersona>(
                path = "/pstn/persona",
                body = request,
            )
        } else {
            throw IOException(extractErrorMessage(err), err)
        }
    }

    suspend fun deletePersona(id: String) {
        try {
            transport.postNoContent(
                path = "/pstn/personas/delete",
                body = PstnDeleteIdRequest(id = id),
            )
        } catch (err: IOException) {
            throw IOException(extractErrorMessage(err), err)
        }
    }

    suspend fun listTemplates(): List<PstnCallTemplate> = try {
        transport.getJson<List<PstnCallTemplate>>("/pstn/templates")
    } catch (err: IOException) {
        if (err.message.orEmpty().contains("HTTP 404")) emptyList()
        else throw IOException(extractErrorMessage(err), err)
    }

    suspend fun saveTemplate(request: PstnTemplateSaveRequest): PstnCallTemplate = try {
        transport.postJson<PstnTemplateSaveRequest, PstnCallTemplate>(
            path = "/pstn/templates",
            body = request,
        )
    } catch (err: IOException) {
        throw IOException(extractErrorMessage(err), err)
    }

    suspend fun deleteTemplate(id: String) {
        try {
            transport.postNoContent(
                path = "/pstn/templates/delete",
                body = PstnDeleteIdRequest(id = id),
            )
        } catch (err: IOException) {
            throw IOException(extractErrorMessage(err), err)
        }
    }

    suspend fun listContacts(): List<PstnContact> = try {
        transport.getJson<List<PstnContact>>("/pstn/contacts")
    } catch (err: IOException) {
        if (err.message.orEmpty().contains("HTTP 404")) emptyList()
        else throw IOException(extractErrorMessage(err), err)
    }

    suspend fun saveContact(request: PstnContactSaveRequest): PstnContact = try {
        transport.postJson<PstnContactSaveRequest, PstnContact>(
            path = "/pstn/contacts",
            body = request,
        )
    } catch (err: IOException) {
        throw IOException(extractErrorMessage(err), err)
    }

    suspend fun deleteContact(id: String) {
        try {
            transport.postNoContent(
                path = "/pstn/contacts/delete",
                body = PstnDeleteIdRequest(id = id),
            )
        } catch (err: IOException) {
            throw IOException(extractErrorMessage(err), err)
        }
    }

    suspend fun listRecentCalls(): List<PstnCallRecord> = try {
        transport.getJson<List<PstnCallRecord>>("/pstn/calls")
    } catch (err: IOException) {
        if (err.message.orEmpty().contains("HTTP 404")) emptyList()
        else throw IOException(extractErrorMessage(err), err)
    }

    suspend fun fetchCallByThread(threadId: String): PstnCallRecord? = try {
        val clean = threadId.trim()
        if (clean.isEmpty()) null else transport.getJson<PstnCallRecord>("/pstn/calls/by-thread/$clean")
    } catch (err: IOException) {
        if (err.message.orEmpty().contains("HTTP 404")) null
        else throw IOException(extractErrorMessage(err), err)
    }

    suspend fun fetchCallReplay(callId: String): PstnCallReplayResponse = try {
        transport.getJson<PstnCallReplayResponse>("/pstn/calls/${callId.trim()}/replay")
    } catch (err: IOException) {
        throw IOException(extractErrorMessage(err), err)
    }

    suspend fun downloadCallRecording(callId: String): Pair<ByteArray, String> = try {
        transport.getBytes(
            path = "/pstn/calls/${callId.trim()}/recording",
            defaultMediaType = "audio/mp4",
        )
    } catch (err: IOException) {
        throw IOException(extractErrorMessage(err), err)
    }

    suspend fun setBluetoothPairable(
        enabled: Boolean = true,
        durationSecs: Int = 60,
    ): PstnDriverStatus = try {
        transport.postJson<PstnBluetoothPairRequest, PstnDriverStatus>(
            path = "/pstn/bluetooth/pair",
            body = PstnBluetoothPairRequest(enabled = enabled, durationSecs = durationSecs),
        )
    } catch (err: IOException) {
        throw IOException(extractErrorMessage(err), err)
    }

    suspend fun prepareCall(request: PstnCallPrepareRequest): PstnCallProposalResponse = try {
        transport.postJson<PstnCallPrepareRequest, PstnCallProposalResponse>(
            path = "/pstn/calls/prepare",
            body = request,
        )
    } catch (err: IOException) {
        throw IOException(extractErrorMessage(err), err)
    }

    suspend fun startCall(
        proposalId: String,
        objectiveOverride: String? = null,
        openingLineOverride: String? = null,
        extraContextOverride: String? = null,
    ): PstnCallStartResponse = try {
        transport.postJson<PstnCallStartRequest, PstnCallStartResponse>(
            path = "/pstn/calls/start",
            body = PstnCallStartRequest(
                proposalId = proposalId,
                objective = objectiveOverride?.trim()?.takeIf { it.isNotEmpty() },
                openingLine = openingLineOverride?.trim()?.takeIf { it.isNotEmpty() },
                extraContext = extraContextOverride?.trim(),
            ),
        )
    } catch (err: IOException) {
        throw IOException(extractErrorMessage(err), err)
    }

    suspend fun setTakeover(
        callId: String,
        active: Boolean,
        releaseSco: Boolean = true,
    ) {
        try {
            transport.postNoContent(
                path = "/pstn/calls/takeover",
                body = PstnTakeoverRequest(
                    callId = callId,
                    active = active,
                    releaseSco = releaseSco,
                ),
            )
        } catch (err: IOException) {
            throw IOException(extractErrorMessage(err), err)
        }
    }

    suspend fun transcribePcm16k(pcm16kBase64: String): VoiceTranscribeResponse = try {
        transport.postJson<VoiceTranscribeRequest, VoiceTranscribeResponse>(
            path = "/voice/transcribe",
            body = VoiceTranscribeRequest(pcm16kBase64 = pcm16kBase64),
        )
    } catch (err: IOException) {
        throw IOException(extractErrorMessage(err), err)
    }

    suspend fun sendDtmf(callId: String, digits: String) {
        try {
            transport.postNoContent(
                path = "/pstn/calls/dtmf",
                body = PstnDtmfRequest(callId = callId, digits = digits),
            )
        } catch (err: IOException) {
            throw IOException(extractErrorMessage(err), err)
        }
    }

    suspend fun sendWhisper(callId: String, text: String, speakNow: Boolean = false) {
        try {
            transport.postNoContent(
                path = "/pstn/calls/whisper",
                body = PstnWhisperRequest(callId = callId, text = text, speakNow = speakNow),
            )
        } catch (err: IOException) {
            throw IOException(extractErrorMessage(err), err)
        }
    }

    suspend fun hangupCall(callId: String) {
        try {
            transport.postNoContent(
                path = "/pstn/calls/hangup",
                body = PstnHangupRequest(callId = callId),
            )
        } catch (err: IOException) {
            throw IOException(extractErrorMessage(err), err)
        }
    }

    private fun extractErrorMessage(err: IOException): String {
        val raw = err.message.orEmpty()
        val jsonStart = raw.indexOf('{')
        if (jsonStart >= 0) {
            val snippet = raw.substring(jsonStart)
            val parsed = runCatching { transport.json.decodeFromString<JsonObject>(snippet) }.getOrNull()
            val serverMsg = parsed?.get("message")?.jsonPrimitive?.contentOrNull
                ?: parsed?.get("error")?.jsonPrimitive?.contentOrNull
            if (!serverMsg.isNullOrBlank()) return serverMsg
        }
        return raw.ifBlank { "网络请求失败，请稍后重试" }
    }
}
