package com.agentreact.android.ui.settings

import com.agentreact.android.core.audio.VoicePreviewAudioPlayer
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.data.repository.VoiceConfigRepository
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class VoicePreviewUiState(
    val loadingVoiceId: String? = null,
    val playingVoiceId: String? = null,
    val error: String? = null,
)

/**
 * 音色试听控制器：
 * - 统一管理试听音频网络拉取、播放生命周期与状态回写，从 AppShell 剥离。
 */
class VoicePreviewController(
    private val voiceConfigRepository: VoiceConfigRepository,
    private val previewPlayer: VoicePreviewAudioPlayer,
    private val prefsProvider: () -> AppPreferences,
    private val scope: CoroutineScope,
    private val callbackDispatcher: CoroutineDispatcher = Dispatchers.Main,
) {
    private val _state = MutableStateFlow(VoicePreviewUiState())
    val state: StateFlow<VoicePreviewUiState> = _state.asStateFlow()

    private var previewJob: Job? = null

    fun startPreview(voiceId: String, isSystem: Boolean, customText: String? = null) {
        stop()
        _state.value = VoicePreviewUiState(loadingVoiceId = voiceId)
        previewJob = scope.launch {
            runCatching {
                voiceConfigRepository.fetchVoicePreview(
                    voiceId = if (isSystem) null else voiceId,
                    systemModelId = if (isSystem) voiceId else null,
                    speed = prefsProvider().speechSpeed,
                    text = customText,
                )
            }.onSuccess { (bytes, mediaType) ->
                _state.value = VoicePreviewUiState(playingVoiceId = voiceId)
                previewPlayer.play(
                    bytes = bytes,
                    mediaType = mediaType,
                    onFinished = {
                        scope.launch(callbackDispatcher) {
                            _state.update { cur ->
                                if (cur.playingVoiceId == voiceId) cur.copy(playingVoiceId = null) else cur
                            }
                        }
                    },
                    onError = { msg ->
                        scope.launch(callbackDispatcher) {
                            _state.update { cur ->
                                cur.copy(playingVoiceId = null, error = msg)
                            }
                        }
                    },
                )
            }.onFailure { err ->
                if (err !is CancellationException) {
                    _state.value = VoicePreviewUiState(error = "试听失败：${err.message}")
                }
            }
        }
    }

    fun stop() {
        previewJob?.cancel()
        previewJob = null
        previewPlayer.stop()
        _state.update { it.copy(loadingVoiceId = null, playingVoiceId = null) }
    }

    fun clearError() {
        _state.update { it.copy(error = null) }
    }

    fun release() {
        stop()
        previewPlayer.release()
    }
}
