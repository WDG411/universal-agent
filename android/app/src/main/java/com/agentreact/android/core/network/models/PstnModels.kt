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
    val name: String = "默认分身",
    @SerialName("self_name") val selfName: String = "",
    @SerialName("speaking_style") val speakingStyle: String = "",
    val background: String = "",
    @SerialName("default_voice_id") val defaultVoiceId: String = "",
    @SerialName("default_speed") val defaultSpeed: Float = 1.0f,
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
)

@Serializable
data class PstnDtmfRequest(
    @SerialName("call_id") val callId: String,
    val digits: String,
)

@Serializable
data class PstnHangupRequest(
    @SerialName("call_id") val callId: String,
)
