package com.agentreact.android.ui.navigation

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import com.agentreact.android.core.audio.VoicePreviewPlayer
import com.agentreact.android.core.network.AgentApiClient
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.PreferencesStore
import com.agentreact.android.core.update.AppUpdater
import com.agentreact.android.voice.VoiceCallController
import com.agentreact.android.voice.WsVoiceTransport
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import java.util.concurrent.atomic.AtomicReference

/**
 * 宿主级 ViewModel：在 Activity 配置变更（旋转屏幕、深浅色切换等）期间保活核心网络、更新、
 * 试听与语音通话控制器，避免 Composable 重组或重建误挂断活跃通话，并消除 livePrefs 重组覆写竞态。
 */
class AppShellViewModel(application: Application) : AndroidViewModel(application) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    val prefsStore = PreferencesStore(application)
    val livePrefs = AtomicReference(AppPreferences())

    private val _prefs = MutableStateFlow(AppPreferences())
    val prefs: StateFlow<AppPreferences> = _prefs.asStateFlow()

    val appUpdater = AppUpdater(application)
    val previewPlayer = VoicePreviewPlayer(application)

    val sessionExpiredHandlerRef = AtomicReference<() -> Unit>({})
    val ensureVoiceThreadHandlerRef = AtomicReference<suspend () -> String>({
        apiClient.createThread("语音通话").threadId
    })

    val apiClient = AgentApiClient(
        baseUrlProvider = { livePrefs.get().serverUrl },
        tokenProvider = { livePrefs.get().accessToken },
        refreshTokenProvider = { livePrefs.get().refreshToken },
        onTokensRefreshed = { newAccess, newRefresh ->
            val updated = livePrefs.updateAndGet { current ->
                current.copy(
                    accessToken = newAccess,
                    refreshToken = newRefresh.ifBlank { current.refreshToken },
                )
            }
            _prefs.value = updated
            scope.launch {
                prefsStore.updateTokens(newAccess, newRefresh)
            }
        },
        onSessionExpired = {
            sessionExpiredHandlerRef.get().invoke()
        },
    )

    val wsTransport = WsVoiceTransport(apiClient)

    val callController = VoiceCallController(
        context = application,
        wsTransport = wsTransport,
        prefsProvider = { livePrefs.get() },
        ensureThreadId = { ensureVoiceThreadHandlerRef.get().invoke() },
    )

    init {
        scope.launch(Dispatchers.IO) {
            runCatching { prefsStore.migratePlaintextTokensIfNeeded() }
        }
        scope.launch {
            prefsStore.preferences.collect { emitted ->
                // 仅在 DataStore 真正发射新快照时更新 livePrefs，避免 Compose 重组用旧快照覆写刚刷新的令牌。
                livePrefs.set(emitted)
                _prefs.value = emitted
            }
        }
    }

    override fun onCleared() {
        previewPlayer.release()
        callController.hangUp()
        scope.cancel()
        super.onCleared()
    }
}
