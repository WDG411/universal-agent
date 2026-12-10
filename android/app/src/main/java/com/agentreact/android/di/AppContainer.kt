package com.agentreact.android.di

import android.app.Application
import com.agentreact.android.core.audio.AndroidCallForegroundGuard
import com.agentreact.android.core.audio.NativeAudioEngine
import com.agentreact.android.core.audio.VoicePreviewPlayer
import com.agentreact.android.core.media.DeviceMediaRepository
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.PreferencesStore
import com.agentreact.android.core.network.SseStreamClient
import com.agentreact.android.core.update.AppUpdater
import com.agentreact.android.core.voice.LocalVoiceModelManager
import com.agentreact.android.core.voice.SherpaOnnxSpeechProcessor
import com.agentreact.android.core.voice.resolveOnDeviceVoiceReadiness
import com.agentreact.android.data.repository.AdminConsoleRepository
import com.agentreact.android.data.repository.AuthRepository
import com.agentreact.android.data.repository.ChatRepository
import com.agentreact.android.data.repository.KnowledgeRepository
import com.agentreact.android.data.repository.ModelConsoleRepository
import com.agentreact.android.data.repository.VoiceConfigRepository
import com.agentreact.android.voice.BargeInEvaluator
import com.agentreact.android.voice.DualVoiceTransport
import com.agentreact.android.voice.LiveKitVoiceTransport
import com.agentreact.android.voice.VoiceCallController
import com.agentreact.android.voice.WsVoiceTransport
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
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
        baseUrlProvider = { livePrefs.get().serverUrl },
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
    val appUpdater = AppUpdater(application)
    val previewPlayer = VoicePreviewPlayer(application)
    val localVoiceModelManager = LocalVoiceModelManager(
        context = application,
        transport = httpTransport,
        scope = appScope,
    )

    val sherpaSpeechProcessor = SherpaOnnxSpeechProcessor(localVoiceModelManager)

    private val clientTtsPredicate: (AppPreferences) -> Boolean = { prefs ->
        resolveOnDeviceVoiceReadiness(prefs, localVoiceModelManager).useLocalTts
    }
    private val wsVoiceTransport = WsVoiceTransport(
        transport = httpTransport,
        clientTtsEnabled = clientTtsPredicate,
    )
    private val liveKitVoiceTransport = LiveKitVoiceTransport(
        appContext = application.applicationContext,
        transport = httpTransport,
        clientTtsEnabled = clientTtsPredicate,
    )
    private val voiceTransport = DualVoiceTransport(
        webRtcTransport = liveKitVoiceTransport,
        wsTransport = wsVoiceTransport,
    )
    private val audioPort = NativeAudioEngine(application)
    private val foregroundGuard = AndroidCallForegroundGuard(application)

    fun createVoiceCallController(
        ensureThreadId: suspend () -> String,
    ): VoiceCallController = VoiceCallController(
        voiceTransport = voiceTransport,
        audioPort = audioPort,
        foregroundGuard = foregroundGuard,
        bargeInEvaluator = BargeInEvaluator { asrModelId, wavBytes, speakingContext ->
            voiceConfigRepository.evaluateBargeIn(asrModelId, wavBytes, speakingContext)
        },
        prefsProvider = { livePrefs.get() },
        ensureThreadId = ensureThreadId,
        onDeviceProcessor = sherpaSpeechProcessor,
    )

    init {
        appScope.launch(Dispatchers.IO) {
            runCatching { prefsStore.migratePlaintextTokensIfNeeded() }
        }
        appScope.launch {
            prefsStore.preferences.collect { emitted ->
                // 仅在 DataStore 真正发射新快照时更新 livePrefs，避免 Compose 重组用旧快照覆写刚刷新的令牌。
                livePrefs.set(emitted)
                _prefs.value = emitted
            }
        }
    }
}
