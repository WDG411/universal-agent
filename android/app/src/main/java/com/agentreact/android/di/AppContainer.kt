package com.agentreact.android.di

import android.app.Application
import com.agentreact.android.core.audio.PstnRecordingPlayerController
import com.agentreact.android.core.audio.VoicePreviewPlayer
import com.agentreact.android.core.contacts.DeviceContactsRepository
import com.agentreact.android.core.media.DeviceMediaRepository
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.DEFAULT_SERVER_URL
import com.agentreact.android.core.network.PreferencesStore
import com.agentreact.android.core.network.SseStreamClient
import com.agentreact.android.core.update.AppUpdater
import com.agentreact.android.data.repository.AdminConsoleRepository
import com.agentreact.android.data.repository.AuthRepository
import com.agentreact.android.data.repository.ChatRepository
import com.agentreact.android.data.repository.KnowledgeRepository
import com.agentreact.android.data.repository.ModelConsoleRepository
import com.agentreact.android.data.repository.PstnCallRepository
import com.agentreact.android.data.repository.VoiceConfigRepository
import com.agentreact.android.voice.AndroidCallForegroundGuard
import com.agentreact.android.voice.LiveKitVoiceTransport
import com.agentreact.android.voice.PstnCallCoordinator
import com.agentreact.android.voice.PstnLiveKitObserver
import com.agentreact.android.voice.VoiceCallController
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import java.util.concurrent.atomic.AtomicReference

/**
 * 轻量级手写依赖装配容器（AppContainer）：
 * - 统一装配偏好存储、鉴权 HTTP 传输层、SSE 流客户端、全部 6 个领域 Repository、媒体仓储与语音工厂；
 * - 替换原 AppShellViewModel 中的硬编码实例化与 AtomicReference 回调槽。
 */
class AppContainer(
    application: Application,
    private val appScope: CoroutineScope,
) {
    val prefsStore = PreferencesStore(application)
    val livePrefs = AtomicReference(AppPreferences())

    private val _prefs = MutableStateFlow(AppPreferences())
    val prefs: StateFlow<AppPreferences> = _prefs.asStateFlow()

    val updateLivePrefs: ((AppPreferences) -> AppPreferences) -> Unit = { transform ->
        val updated = livePrefs.updateAndGet(transform)
        _prefs.value = updated
    }

    val httpTransport = AuthorizedHttpTransport(
        baseUrlProvider = { DEFAULT_SERVER_URL },
        tokenProvider = { livePrefs.get().accessToken },
        refreshTokenProvider = { livePrefs.get().refreshToken },
        onTokensRefreshed = { newAccess, newRefresh ->
            updateLivePrefs { current ->
                current.copy(
                    accessToken = newAccess,
                    refreshToken = newRefresh.ifBlank { current.refreshToken },
                )
            }
            appScope.launch {
                prefsStore.updateTokens(newAccess, newRefresh)
            }
        },
    )

    val sseClient = SseStreamClient(httpTransport)

    val authRepository = AuthRepository(
        transport = httpTransport,
        prefsStore = prefsStore,
        onLivePrefsUpdated = updateLivePrefs,
        currentPrefsProvider = { livePrefs.get() },
    )

    val chatRepository = ChatRepository(
        transport = httpTransport,
        sseClient = sseClient,
    )

    val knowledgeRepository = KnowledgeRepository(httpTransport)
    val modelConsoleRepository = ModelConsoleRepository(httpTransport)
    val adminConsoleRepository = AdminConsoleRepository(httpTransport)
    val voiceConfigRepository = VoiceConfigRepository(
        transport = httpTransport,
        prefsStore = prefsStore,
        currentPrefsProvider = { livePrefs.get() },
        onLivePrefsUpdated = updateLivePrefs,
    )

    val deviceMediaRepository = DeviceMediaRepository(application)
    val deviceContactsRepository = DeviceContactsRepository(application)
    val pstnCallRepository = PstnCallRepository(httpTransport)
    val appUpdater = AppUpdater(application)
    val previewPlayer = VoicePreviewPlayer(application)
    val pstnRecordingController = PstnRecordingPlayerController(
        context = application.applicationContext,
        repository = pstnCallRepository,
        scope = appScope,
    )

    private val voiceTransport = LiveKitVoiceTransport(
        appContext = application.applicationContext,
        transport = httpTransport,
    )
    private val pstnObserver = PstnLiveKitObserver(
        appContext = application.applicationContext,
    )
    private val foregroundGuard = AndroidCallForegroundGuard(application)

    fun createVoiceCallController(
        ensureThreadId: suspend () -> String,
        knowledgeEnabledProvider: () -> Boolean = { true },
    ): VoiceCallController = VoiceCallController(
        voiceTransport = voiceTransport,
        foregroundGuard = foregroundGuard,
        prefsProvider = { livePrefs.get() },
        ensureThreadId = ensureThreadId,
        knowledgeEnabledProvider = knowledgeEnabledProvider,
    )

    fun createPstnCallCoordinator(
        onCallArchived: (threadId: String?) -> Unit,
    ): PstnCallCoordinator = PstnCallCoordinator(
        repository = pstnCallRepository,
        observerTransport = pstnObserver,
        prefsProvider = { livePrefs.get() },
        onCallArchived = onCallArchived,
    )

    init {
        appScope.launch {
            prefsStore.preferences.collect { emitted ->
                // 仅在 DataStore 真正发射新快照时更新 livePrefs，避免 Compose 重组用旧快照覆写刚刷新的令牌。
                livePrefs.set(emitted)
                _prefs.value = emitted
            }
        }
    }
}
