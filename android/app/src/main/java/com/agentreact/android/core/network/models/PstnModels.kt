@file:OptIn(kotlinx.serialization.ExperimentalSerializationApi::class)

package com.agentreact.android.core.network

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class PairedBtDeviceInfo(
    val address: String = "",
    val name: String = "",
    val connected: Boolean = false,
    @SerialName("hfp_slc_ready") val hfpSlcReady: Boolean = false,
)

@Serializable
data class PstnDriverStatus(
    val driver: String = "bluez_hfp",
    val ready: Boolean = false,
    @SerialName("adapter_powered") val adapterPowered: Boolean = false,
    val pairable: Boolean = false,
    @SerialName("pairable_remaining_secs") val pairableRemainingSecs: Int = 0,
    @SerialName("adapter_alias") val adapterAlias: String = "Universal-Agent-G15",
    @SerialName("connected_device_name") val connectedDeviceName: String? = null,
    @SerialName("connected_device_address") val connectedDeviceAddress: String? = null,
    @SerialName("paired_devices") val pairedDevices: List<PairedBtDeviceInfo> = emptyList(),
    @SerialName("active_call_state") val activeCallState: String? = null,
    val detail: String = "",
)

@Serializable
data class ActiveBridgeCallInfo(
    @SerialName("call_id") val callId: String = "",
    @SerialName("thread_id") val threadId: String = "",
    @SerialName("room_name") val roomName: String = "",
    @SerialName("phone_number") val phoneNumber: String = "",
    @SerialName("contact_name") val contactName: String = "",
    val state: String = "dialing",
    @SerialName("human_takeover") val humanTakeover: Boolean = false,
    @SerialName("duration_ms") val durationMs: Long = 0L,
)

@Serializable
data class PstnStatusResponse(
    val available: Boolean = false,
    val driver: PstnDriverStatus? = null,
    @SerialName("active_call") val activeCall: ActiveBridgeCallInfo? = null,
    val detail: String? = null,
    val featureSupported: Boolean = true,
)

@Serializable
data class PstnPersona(
    val id: String? = null,
    val name: String = "默认分身",
    @SerialName("self_name") val selfName: String = "",
    @SerialName("speaking_style") val speakingStyle: String = "",
    val background: String = "",
    @SerialName("default_voice_id") val defaultVoiceId: String = "",
    @SerialName("default_speed") val defaultSpeed: Float = 1.0f,
    @SerialName("is_default") val isDefault: Boolean = true,
    @SerialName("updated_at") val updatedAt: String? = null,
)

@Serializable
data class PstnPersonaSaveRequest(
    val id: String? = null,
    val name: String = "默认分身",
    @SerialName("self_name") val selfName: String = "",
    @SerialName("speaking_style") val speakingStyle: String = "",
    val background: String = "",
    @SerialName("default_voice_id") val defaultVoiceId: String = "",
    @SerialName("default_speed") val defaultSpeed: Float = 1.0f,
    @SerialName("is_default") val isDefault: Boolean = true,
)

@Serializable
data class PstnCallTemplate(
    val id: String = "",
    val title: String = "",
    @SerialName("objective_template") val objectiveTemplate: String = "",
    @SerialName("opening_line_template") val openingLineTemplate: String = "",
    @SerialName("extra_context") val extraContext: String = "",
    @SerialName("persona_id") val personaId: String? = null,
    @SerialName("sort_order") val sortOrder: Int = 0,
    @SerialName("updated_at") val updatedAt: String = "",
)

@Serializable
data class PstnTemplateSaveRequest(
    val id: String? = null,
    val title: String,
    @SerialName("objective_template") val objectiveTemplate: String,
    @SerialName("opening_line_template") val openingLineTemplate: String = "",
    @SerialName("extra_context") val extraContext: String = "",
    @SerialName("persona_id") val personaId: String? = null,
    @SerialName("sort_order") val sortOrder: Int = 0,
)

@Serializable
data class PstnContact(
    val id: String = "",
    @SerialName("display_name") val displayName: String = "",
    @SerialName("phone_number") val phoneNumber: String = "",
    val nickname: String = "",
    val relationship: String = "",
    @SerialName("preferred_persona_id") val preferredPersonaId: String? = null,
    @SerialName("profile_background") val profileBackground: String = "",
    @SerialName("communication_tips") val communicationTips: String = "",
    val notes: String = "",
    @SerialName("call_count") val callCount: Int = 0,
    @SerialName("last_called_at") val lastCalledAt: String? = null,
    @SerialName("updated_at") val updatedAt: String = "",
)

@Serializable
data class PstnContactSaveRequest(
    val id: String? = null,
    @SerialName("display_name") val displayName: String,
    @SerialName("phone_number") val phoneNumber: String,
    val nickname: String = "",
    val relationship: String = "",
    @SerialName("preferred_persona_id") val preferredPersonaId: String? = null,
    @SerialName("profile_background") val profileBackground: String = "",
    @SerialName("communication_tips") val communicationTips: String = "",
    val notes: String = "",
)

@Serializable
data class PstnDeleteIdRequest(
    val id: String,
)

@Serializable
data class PstnCallRecord(
    val id: String = "",
    @SerialName("proposal_id") val proposalId: String = "",
    @SerialName("call_id") val callId: String? = null,
    @SerialName("thread_id") val threadId: String? = null,
    @SerialName("phone_number") val phoneNumber: String = "",
    @SerialName("contact_name") val contactName: String = "",
    val objective: String = "",
    @SerialName("opening_line") val openingLine: String = "",
    @SerialName("opening_line_source") val openingLineSource: String = "",
    @SerialName("driver_kind") val driverKind: String = "",
    val status: String = "",
    @SerialName("end_reason") val endReason: String = "",
    val summary: String = "",
    @SerialName("dtmf_history") val dtmfHistory: String = "",
    @SerialName("human_takeover_used") val humanTakeoverUsed: Boolean = false,
    @SerialName("turn_count") val turnCount: Int = 0,
    @SerialName("duration_ms") val durationMs: Long = 0L,
    @SerialName("recording_status") val recordingStatus: String = "none",
    @SerialName("recording_duration_ms") val recordingDurationMs: Long = 0L,
    @SerialName("recording_size_bytes") val recordingSizeBytes: Long = 0L,
    @SerialName("created_at") val createdAt: String = "",
    @SerialName("ended_at") val endedAt: String? = null,
)

@Serializable
data class PstnCallReplayEvent(
    val seq: Long = 0L,
    @SerialName("event_type") val eventType: String = "",
    val speaker: String = "system",
    val content: String = "",
    @SerialName("offset_ms") val offsetMs: Long = 0L,
    @SerialName("created_at") val createdAt: String = "",
)

@Serializable
data class PstnCallReplayResponse(
    val call: PstnCallRecord = PstnCallRecord(),
    val events: List<PstnCallReplayEvent> = emptyList(),
)

@Serializable
data class PstnBluetoothPairRequest(
    val enabled: Boolean = true,
    @SerialName("duration_secs") val durationSecs: Int = 60,
)

@Serializable
data class PstnCallPrepareRequest(
    @SerialName("phone_number") val phoneNumber: String,
    @SerialName("contact_name") val contactName: String = "",
    val objective: String,
    @SerialName("extra_context") val extraContext: String? = null,
    @SerialName("opening_line") val openingLine: String? = null,
    @SerialName("voice_id") val voiceId: String? = null,
    val speed: Float = 1.0f,
    @SerialName("thread_id") val threadId: String? = null,
    @SerialName("persona_id") val personaId: String? = null,
)

@Serializable
data class PstnCallProposalResponse(
    @SerialName("proposal_id") val proposalId: String = "",
    @SerialName("phone_number") val phoneNumber: String = "",
    @SerialName("contact_name") val contactName: String = "",
    val objective: String = "",
    @SerialName("extra_context") val extraContext: String = "",
    @SerialName("opening_line") val openingLine: String = "",
    @SerialName("opening_line_source") val openingLineSource: String = "template",
    @SerialName("voice_id") val voiceId: String = "",
    val speed: Float = 1.0f,
    @SerialName("thread_id") val threadId: String? = null,
    @SerialName("expires_in_secs") val expiresInSecs: Int = 600,
)

@Serializable
data class PstnCallStartRequest(
    @SerialName("proposal_id") val proposalId: String,
    val objective: String? = null,
    @SerialName("opening_line") val openingLine: String? = null,
    @SerialName("extra_context") val extraContext: String? = null,
)

@Serializable
data class PstnCallStartResponse(
    @SerialName("call_id") val callId: String = "",
    @SerialName("thread_id") val threadId: String = "",
    @SerialName("room_name") val roomName: String = "",
    @SerialName("livekit_url") val livekitUrl: String = "",
    val token: String = "",
    val identity: String = "",
    val driver: String = "bluez_hfp",
    @SerialName("phone_number") val phoneNumber: String = "",
    @SerialName("contact_name") val contactName: String = "",
    val objective: String = "",
    @SerialName("opening_line") val openingLine: String = "",
    @SerialName("voice_id") val voiceId: String = "",
)

@Serializable
data class PstnTakeoverRequest(
    @SerialName("call_id") val callId: String,
    val active: Boolean,
    @SerialName("release_sco") val releaseSco: Boolean = true,
)

@Serializable
data class VoiceTranscribeRequest(
    @SerialName("pcm_16k_base64") val pcm16kBase64: String,
)

@Serializable
data class VoiceTranscribeResponse(
    val text: String = "",
    val lang: String = "",
    val emotion: String = "",
    @SerialName("duration_ms") val durationMs: Long = 0L,
    @SerialName("asr_ms") val asrMs: Long = 0L,
)

@Serializable
data class PstnDtmfRequest(
    @SerialName("call_id") val callId: String,
    val digits: String,
)

@Serializable
data class PstnWhisperRequest(
    @SerialName("call_id") val callId: String,
    val text: String,
    @SerialName("speak_now") val speakNow: Boolean = false,
)

@Serializable
data class PstnHangupRequest(
    @SerialName("call_id") val callId: String,
)
