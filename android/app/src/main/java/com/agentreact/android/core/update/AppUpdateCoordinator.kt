package com.agentreact.android.core.update

import com.agentreact.android.BuildConfig
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.SseStreamClient
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean

/**
 * 应用更新协调器：
 * - 封装自动检查更新、SSE 发布事件实时订阅、静默下载与触发系统安装器；
 * - 暴露单一 `StateFlow<UpdateState>`，使用 [AtomicBoolean] 抢先占位杜绝并发启动双下载。
 */
class AppUpdateCoordinator(
    private val appUpdater: AppUpdateGateway,
    private val transport: AuthorizedHttpTransport,
    private val sseClient: SseStreamClient,
    private val prefsProvider: () -> AppPreferences,
    private val scope: CoroutineScope,
) {
    private val _state = MutableStateFlow<UpdateState>(UpdateState.Idle)
    val state: StateFlow<UpdateState> = _state.asStateFlow()

    private val downloadActive = AtomicBoolean(false)
    private var handledAutoUpdateBuild: Int = 0
    private var monitorJob: Job? = null
    private var downloadJob: Job? = null

    fun startMonitoring() {
        monitorJob?.cancel()
        if (prefsProvider().accessToken.isBlank()) return
        monitorJob = scope.launch {
            launch {
                appUpdater.checkForUpdate(transport).onSuccess { info ->
                    if (info != null) {
                        handleIncomingRelease(info)
                    }
                }
            }
            appUpdater.subscribeReleaseEvents(transport, sseClient).collect { info ->
                handleIncomingRelease(info)
            }
        }
    }

    fun stopMonitoring() {
        monitorJob?.cancel()
        monitorJob = null
    }

    fun checkManually() {
        scope.launch {
            _state.value = UpdateState.Checking
            appUpdater.checkForUpdate(transport)
                .onSuccess { info ->
                    _state.value = if (info == null) {
                        UpdateState.UpToDate(BuildConfig.VERSION_NAME)
                    } else {
                        UpdateState.Available(info)
                    }
                }
                .onFailure { err ->
                    _state.value = UpdateState.Error(err.message ?: "检查更新失败")
                }
        }
    }

    fun downloadAndInstall(info: UpdateInfo) {
        if (!downloadActive.compareAndSet(false, true)) return
        _state.value = UpdateState.Downloading(info, 0f, 0L)
        downloadJob = scope.launch {
            try {
                appUpdater.downloadApk(info) { progress, downloaded ->
                    _state.value = UpdateState.Downloading(info, progress, downloaded)
                }.onSuccess { apkFile ->
                    appUpdater.showUpdateReadyNotification(info, apkFile)
                    val launched = appUpdater.installApk(apkFile)
                    _state.value = UpdateState.ReadyToInstall(
                        info = info,
                        apkFile = apkFile,
                        needsPermissionHint = !launched,
                    )
                }.onFailure { err ->
                    if (err !is CancellationException) {
                        _state.value = UpdateState.Error(err.message ?: "下载更新失败")
                    }
                }
            } finally {
                downloadActive.set(false)
            }
        }
    }

    fun installApk(apkFile: File) {
        val current = _state.value as? UpdateState.ReadyToInstall
        val launched = appUpdater.installApk(apkFile)
        if (current != null) {
            _state.value = current.copy(needsPermissionHint = !launched)
        }
    }

    fun cancelAll() {
        stopMonitoring()
        downloadJob?.cancel()
        downloadJob = null
        downloadActive.set(false)
    }

    private fun handleIncomingRelease(info: UpdateInfo) {
        if (info.buildNumber <= BuildConfig.VERSION_CODE) return
        if (info.buildNumber <= handledAutoUpdateBuild) return
        handledAutoUpdateBuild = info.buildNumber
        if (!downloadActive.get() && _state.value !is UpdateState.Downloading) {
            _state.value = UpdateState.Available(info)
        }
        if (prefsProvider().autoDownloadUpdates) {
            downloadAndInstall(info)
        }
    }
}
