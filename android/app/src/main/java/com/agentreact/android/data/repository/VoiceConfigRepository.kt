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

data class VoiceSelectionValidation(
    val reconciledAsrId: String? = null,
    val selectedVoiceUnavailableReason: String? = null,
)

data class VoiceConfigReconcileResult(
    val config: VoiceConfiguration,
    val selectedVoiceUnavailableReason: String? = null,
)

/**
 * 语音配置与语义打断领域仓储：
 * - 拉取语音配置并执行只读音色可用性校验（严禁静默跨音色/跨引擎回退与改写）；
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

    suspend fun fetchAndReconcileVoiceConfig(): VoiceConfigReconcileResult {
        val config = fetchVoiceConfig()
        val validation = validateSelection(config, currentPrefsProvider())
        if (validation.reconciledAsrId != null) {
            onLivePrefsUpdated { current ->
                current.copy(selectedAsrId = validation.reconciledAsrId)
            }
            prefsStore.updateVoiceSelection(asrId = validation.reconciledAsrId)
        }
        return VoiceConfigReconcileResult(
            config = config,
            selectedVoiceUnavailableReason = validation.selectedVoiceUnavailableReason,
        )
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
         * 纯函数只读校验：检查当前所选音色在服务端配置中是否可用。
         * 绝不静默改写 `selectedVoiceId` 或 `selectedVoiceIsSystem`，不可用时返回明确提示由用户手动切换。
         */
        fun validateSelectedVoice(
            config: VoiceConfiguration?,
            current: AppPreferences,
        ): String? {
            if (config == null) return null
            if (current.selectedVoiceId.isBlank()) {
                return "尚未选择播报音色，请在语音设置中手动选择音色"
            }
            return if (current.selectedVoiceIsSystem) {
                val systemVoiceIds = config.systemVoices.map { it.id }
                when {
                    systemVoiceIds.isEmpty() ->
                        "当前系统音色列表不可用，请刷新配置或在语音设置中手动切换音色"
                    current.selectedVoiceId !in systemVoiceIds ->
                        "当前所选系统音色不可用，请在语音设置中手动切换音色"
                    else -> null
                }
            } else {
                val matched = config.voices.find { it.id == current.selectedVoiceId }
                when {
                    matched == null ->
                        "当前所选专属音色不存在或暂不可用，请在语音设置中手动切换音色"
                    matched.status != "ready" ->
                        "当前所选专属音色「${matched.name}」暂不可用（状态：${matched.status}），请稍后重试或在语音设置中手动切换"
                    else -> null
                }
            }
        }

        /**
         * 纯函数校验：仅对缺失的 ASR 给出默认候选，对 TTS 音色只返回只读校验原因，绝不静默切换音色或引擎。
         */
        fun validateSelection(
            config: VoiceConfiguration,
            current: AppPreferences,
        ): VoiceSelectionValidation {
            val validAsrIds = config.asrModels.map { it.id }
            val nextAsr = if (validAsrIds.isNotEmpty() && current.selectedAsrId !in validAsrIds) {
                validAsrIds.first()
            } else {
                null
            }
            return VoiceSelectionValidation(
                reconciledAsrId = nextAsr,
                selectedVoiceUnavailableReason = validateSelectedVoice(config, current),
            )
        }
    }
}
