package com.agentreact.android.voice

import com.agentreact.android.core.network.PstnCallProposalResponse
import com.agentreact.android.core.network.PstnCallRecord
import com.agentreact.android.core.network.PstnCallTemplate
import com.agentreact.android.core.network.PstnContact
import com.agentreact.android.core.network.PstnDriverStatus
import com.agentreact.android.core.network.PstnPersona
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull

sealed interface PstnObserverEvent {
    data object Connected : PstnObserverEvent
    data class Disconnected(val reason: String? = null) : PstnObserverEvent
    data class CallStateChanged(
        val callId: String,
        val state: String,
        val phoneNumber: String = "",
        val contactName: String = "",
        val driver: String = "",
        val reason: String = "",
        val durationMs: Long = 0L,
    ) : PstnObserverEvent
    data class DtmfSent(
        val callId: String,
        val digit: String,
    ) : PstnObserverEvent
    data class WhisperAck(
        val text: String,
        val speakNow: Boolean = false,
    ) : PstnObserverEvent
    data class RemoteTranscript(val text: String) : PstnObserverEvent
    data class AssistantToken(val delta: String) : PstnObserverEvent
    data class TurnStart(val turnId: String?) : PstnObserverEvent
    data class TurnDone(val turnId: String?) : PstnObserverEvent
    data class HardCancel(val reason: String) : PstnObserverEvent
    data class Error(val message: String, val code: String? = null) : PstnObserverEvent
}

enum class PstnCaptionSpeaker {
    REMOTE,
    AI,
    OWNER_WHISPER,
}

data class PstnCaptionLine(
    val id: Long,
    val isAi: Boolean,
    val text: String,
    val speaker: PstnCaptionSpeaker = if (isAi) PstnCaptionSpeaker.AI else PstnCaptionSpeaker.REMOTE,
)

data class PstnSetupDraft(
    val phoneNumber: String = "",
    val contactName: String = "",
    val objective: String = "",
    val extraContext: String = "",
    val customOpeningLine: String = "",
    val proposalObjective: String = "",
    val proposalOpeningLine: String = "",
    val proposalExtraContext: String = "",
) {
    val hasContent: Boolean
        get() = phoneNumber.isNotBlank() ||
            contactName.isNotBlank() ||
            objective.isNotBlank() ||
            extraContext.isNotBlank() ||
            customOpeningLine.isNotBlank()
}

data class PstnMonitorUiState(
    val featureSupported: Boolean = true,
    val showSetupSheet: Boolean = false,
    val prefillContactName: String = "",
    val prefillPhoneNumber: String = "",
    val prefillObjective: String = "",
    val setupDraft: PstnSetupDraft = PstnSetupDraft(),
    val isLoadingStatus: Boolean = false,
    val isPairingBluetooth: Boolean = false,
    val bridgeAvailable: Boolean = false,
    val driverStatus: PstnDriverStatus? = null,
    val statusDetail: String = "",
    val persona: PstnPersona = PstnPersona(),
    val personas: List<PstnPersona> = emptyList(),
    val selectedPersonaId: String? = null,
    val templates: List<PstnCallTemplate> = emptyList(),
    val contacts: List<PstnContact> = emptyList(),
    val recentCalls: List<PstnCallRecord> = emptyList(),
    val isLoadingPersona: Boolean = false,
    val isSavingPersona: Boolean = false,
    val isSavingAsset: Boolean = false,
    val personaStatusMessage: String? = null,
    val assetStatusMessage: String? = null,
    val isPreparing: Boolean = false,
    val pendingProposal: PstnCallProposalResponse? = null,
    val isStartingCall: Boolean = false,
    val activeCallId: String? = null,
    val activeThreadId: String? = null,
    val phoneNumber: String = "",
    val contactName: String = "",
    val objective: String = "",
    val openingLine: String = "",
    val driverKind: String = "bluez_hfp",
    val callPhase: String = "idle", // idle | dialing | ringing | active | human_takeover | ended | failed
    val endReason: String = "",
    val humanTakeover: Boolean = false,
    val monitorAudioEnabled: Boolean = false,
    val remoteControlMode: Boolean = false,
    val isSendingWhisper: Boolean = false,
    val isTranscribingWhisper: Boolean = false,
    val elapsedSeconds: Int = 0,
    val captions: List<PstnCaptionLine> = emptyList(),
    val dtmfHistory: List<String> = emptyList(),
    val error: String? = null,
) {
    val isCallOverlayVisible: Boolean
        get() = activeCallId != null
}

interface PstnObserverTransport {
    fun connect(
        livekitUrl: String,
        token: String,
        driverKind: String,
        initialListenAudio: Boolean = driverKind != "bluez_hfp",
        remoteControlMode: Boolean = driverKind != "bluez_hfp",
        onEvent: (PstnObserverEvent) -> Unit,
    )
    fun sendTakeover(active: Boolean, releaseSco: Boolean = true)
    fun sendDtmf(digits: String)
    fun sendWhisper(text: String, speakNow: Boolean = false)
    fun sendHangup(reason: String = "user_hangup")
    fun setMonitorAudioEnabled(enabled: Boolean)
    fun setRemoteControlMode(enabled: Boolean)
    fun setTakeoverAudioActive(active: Boolean, keepScoAttached: Boolean = false)
    fun close()
}

/**
 * 纯 JVM PSTN 三方房间 DataChannel 信令编解码器。
 */
object PstnCallSignalingParser {
    private val json = Json { ignoreUnknownKeys = true }

    fun encodeTakeover(active: Boolean, releaseSco: Boolean = true): JsonObject = buildJsonObject {
        put("type", JsonPrimitive("human_takeover"))
        put("active", JsonPrimitive(active))
        put("release_sco", JsonPrimitive(releaseSco))
    }

    fun encodeDtmf(digits: String): JsonObject = buildJsonObject {
        put("type", JsonPrimitive("send_dtmf"))
        put("digits", JsonPrimitive(digits))
    }

    fun encodeWhisper(text: String, speakNow: Boolean = false): JsonObject = buildJsonObject {
        put("type", JsonPrimitive("whisper_hint"))
        put("text", JsonPrimitive(text))
        put("speak_now", JsonPrimitive(speakNow))
    }

    fun encodeHangup(reason: String = "user_hangup"): JsonObject = buildJsonObject {
        put("type", JsonPrimitive("hangup_call"))
        put("reason", JsonPrimitive(reason))
    }

    fun decodeDownstream(rawJson: String): PstnObserverEvent? {
        val root = runCatching { json.decodeFromString<JsonObject>(rawJson) }.getOrNull() ?: return null

        root["call_state"]?.let { elem ->
            val obj = runCatching { elem.jsonObject }.getOrNull() ?: return null
            val callId = obj["call_id"]?.jsonPrimitive?.contentOrNull.orEmpty()
            val state = obj["state"]?.jsonPrimitive?.contentOrNull.orEmpty()
            if (state.isNotEmpty()) {
                return PstnObserverEvent.CallStateChanged(
                    callId = callId,
                    state = state,
                    phoneNumber = obj["phone_number"]?.jsonPrimitive?.contentOrNull.orEmpty(),
                    contactName = obj["contact_name"]?.jsonPrimitive?.contentOrNull.orEmpty(),
                    driver = obj["driver"]?.jsonPrimitive?.contentOrNull.orEmpty(),
                    reason = obj["reason"]?.jsonPrimitive?.contentOrNull.orEmpty(),
                    durationMs = obj["duration_ms"]?.jsonPrimitive?.longOrNull
                        ?: obj["duration_ms"]?.jsonPrimitive?.intOrNull?.toLong()
                        ?: 0L,
                )
            }
        }

        root["dtmf_sent"]?.let { elem ->
            val obj = runCatching { elem.jsonObject }.getOrNull() ?: return null
            val callId = obj["call_id"]?.jsonPrimitive?.contentOrNull.orEmpty()
            val digit = obj["digit"]?.jsonPrimitive?.contentOrNull.orEmpty()
            if (digit.isNotEmpty()) {
                return PstnObserverEvent.DtmfSent(callId = callId, digit = digit)
            }
        }

        root["whisper_ack"]?.let { elem ->
            val obj = runCatching { elem.jsonObject }.getOrNull() ?: return null
            val text = obj["text"]?.jsonPrimitive?.contentOrNull.orEmpty()
            val speakNow = obj["speak_now"]?.jsonPrimitive?.booleanOrNull ?: false
            if (text.isNotBlank()) {
                return PstnObserverEvent.WhisperAck(text = text, speakNow = speakNow)
            }
        }

        return when (val base = VoiceSignalingCodec.decodeDownstream(rawJson, json)) {
            is VoiceSignalingMessage.TranscriptFinal -> {
                if (base.text.isNotBlank()) PstnObserverEvent.RemoteTranscript(base.text) else null
            }
            is VoiceSignalingMessage.AssistantToken -> {
                if (base.text.isNotEmpty()) PstnObserverEvent.AssistantToken(base.text) else null
            }
            is VoiceSignalingMessage.TurnStart -> PstnObserverEvent.TurnStart(base.turnId)
            is VoiceSignalingMessage.TurnDone -> PstnObserverEvent.TurnDone(base.turnId)
            is VoiceSignalingMessage.HardCancel -> PstnObserverEvent.HardCancel(base.reason)
            is VoiceSignalingMessage.Error -> PstnObserverEvent.Error(base.message, base.code)
            else -> null
        }
    }
}
