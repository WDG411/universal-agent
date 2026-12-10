package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.PreferencesStore
import com.agentreact.android.core.network.VoiceBargeInResponse
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.core.network.VoicePreviewRequest
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.MultipartBody
import okhttp3.RequestBody.Companion.toRequestBody

data class VoiceSelectionPatch(
    val asrId: String? = null,
    val voiceId: String? = null,
    val isSystem: Boolean? = null,
)

/**
 * 语音配置与语义打断领域仓储：
 * - 拉取语音配置并执行合法性兜底校正（reconcileVoiceConfig），确保本地已选 ASR / 音色失效时自动回退至可用项；
 * - 负责音色试听音频拉取与实时通话两层语义打断评估（/voice/barge-in）。
 */
class VoiceConfigRepository(
    private val transport: AuthorizedHttpTransport,
    private val prefsStore: PreferencesStore,
    private val currentPrefsProvider: () -> AppPreferences,
    private val onLivePrefsUpdated: ((AppPreferences) -> AppPreferences) -> Unit,
) {
    private val wavMedia = "audio/wav".toMediaType()

    suspend fun fetchVoiceConfig(): VoiceConfiguration =
        transport.getJson("/voice/config")

    suspend fun fetchAndReconcileVoiceConfig(): VoiceConfiguration {
        val config = fetchVoiceConfig()
        val patch = computeReconciledSelection(config, currentPrefsProvider())
        if (patch != null) {
            onLivePrefsUpdated { current ->
                current.copy(
                    selectedAsrId = patch.asrId ?: current.selectedAsrId,
                    selectedVoiceId = patch.voiceId ?: current.selectedVoiceId,
                    selectedVoiceIsSystem = patch.isSystem ?: current.selectedVoiceIsSystem,
                )
            }
            prefsStore.updateVoiceSelection(
                asrId = patch.asrId,
                voiceId = patch.voiceId,
                isSystem = patch.isSystem,
            )
        }
        return config
    }

    suspend fun fetchVoicePreview(
        voiceId: String? = null,
        systemModelId: String? = null,
        speed: Float = 1.0f,
    ): Pair<ByteArray, String> = transport.postForBytes(
        path = "/voice/preview",
        body = VoicePreviewRequest(
            voiceId = voiceId,
            systemModelId = systemModelId,
            speed = speed.coerceIn(0.8f, 1.4f),
        ),
        serializer = VoicePreviewRequest.serializer(),
        defaultMediaType = "audio/mpeg",
    )

    suspend fun evaluateBargeIn(
        asrModelId: String,
        wavBytes: ByteArray,
        speakingContext: String,
    ): VoiceBargeInResponse = transport.postMultipartJson("/voice/barge-in") {
        MultipartBody.Builder()
            .setType(MultipartBody.FORM)
            .addFormDataPart("asr_model_id", asrModelId)
            .addFormDataPart("speaking_context", speakingContext)
            .addFormDataPart("models", "{}")
            .addFormDataPart("audio", "barge-in.wav", wavBytes.toRequestBody(wavMedia))
            .build()
    }

    companion object {
        /**
         * 纯函数合法性兜底：检查本地持久化选中的 ASR 与音色是否仍在服务端可用列表中。
         * 若全部有效返回 null；否则返回需要回退修正的字段补丁。
         */
        fun computeReconciledSelection(
            config: VoiceConfiguration,
            current: AppPreferences,
        ): VoiceSelectionPatch? {
            val validAsrIds = config.asrModels.map { it.id }
            val nextAsr = if (validAsrIds.isNotEmpty() && current.selectedAsrId !in validAsrIds) {
                validAsrIds.first()
            } else {
                null
            }

            val readyCustomIds = config.voices.filter { it.status == "ready" }.map { it.id }
            val systemVoiceIds = config.systemVoices.map { it.id }
            val voiceStillValid = if (current.selectedVoiceIsSystem) {
                current.selectedVoiceId in systemVoiceIds
            } else {
                current.selectedVoiceId in readyCustomIds
            }

            var nextVoiceId: String? = null
            var nextVoiceIsSystem: Boolean? = null
            if (!voiceStillValid) {
                when {
                    systemVoiceIds.isNotEmpty() -> {
                        nextVoiceId = systemVoiceIds.first()
                        nextVoiceIsSystem = true
                    }
                    readyCustomIds.isNotEmpty() -> {
                        nextVoiceId = readyCustomIds.first()
                        nextVoiceIsSystem = false
                    }
                }
            }

            return if (nextAsr != null || nextVoiceId != null) {
                VoiceSelectionPatch(
                    asrId = nextAsr,
                    voiceId = nextVoiceId,
                    isSystem = nextVoiceIsSystem,
                )
            } else {
                null
            }
        }
    }
}
