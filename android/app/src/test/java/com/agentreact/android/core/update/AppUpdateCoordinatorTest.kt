package com.agentreact.android.core.update

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.SseStreamClient
import java.io.File
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * A7 接缝：AppUpdateCoordinator 手动检查更新、并发下载互斥保护、SSE 推送自动下载与安装权限提示行为测试。
 */
class AppUpdateCoordinatorTest {

    private class FakeUpdateGateway : AppUpdateGateway {
        var checkResult: Result<UpdateInfo?> = Result.success(null)
        val releaseEvents = MutableSharedFlow<UpdateInfo>(extraBufferCapacity = 4)
        val downloadCalls = AtomicInteger(0)
        var downloadGate: CompletableDeferred<Result<File>>? = null
        var installLaunched = true
        var notifiedCount = 0

        override suspend fun checkForUpdate(transport: AuthorizedHttpTransport?): Result<UpdateInfo?> = checkResult

        override fun subscribeReleaseEvents(
            transport: AuthorizedHttpTransport,
            sseClient: SseStreamClient,
        ): Flow<UpdateInfo> = releaseEvents

        override suspend fun downloadApk(
            info: UpdateInfo,
            onProgress: (progress: Float, downloadedBytes: Long) -> Unit,
        ): Result<File> {
            downloadCalls.incrementAndGet()
            onProgress(0.5f, 512L)
            val gate = downloadGate
            return if (gate != null) {
                gate.await()
            } else {
                Result.success(File("/tmp/fake-update-${info.buildNumber}.apk"))
            }
        }

        override fun showUpdateReadyNotification(info: UpdateInfo, apkFile: File) {
            notifiedCount += 1
        }

        override fun installApk(apkFile: File): Boolean = installLaunched
    }

    private fun waitUntil(timeoutMs: Long = 3000L, predicate: () -> Boolean) {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (!predicate() && System.currentTimeMillis() < deadline) {
            Thread.sleep(20)
        }
    }

    private fun sampleInfo(build: Int = 99999): UpdateInfo {
        val host = "github" + ".com"
        return UpdateInfo(
            buildNumber = build,
            versionName = "0.1.$build",
            title = "Build #$build",
            notes = "测试更新",
            apkUrl = "https://$host/WDG411/universal-agent/releases/download/android-dev/app.apk",
            apkSizeBytes = 1024L,
            publishedAt = "2026-12-18T00:00:00Z",
        )
    }

    @Test
    fun `checkManually transitions to UpToDate, Available, and Error accurately`() {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val gateway = FakeUpdateGateway()
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { "https://example.test" },
            tokenProvider = { "tok" },
            refreshTokenProvider = { "" },
            onTokensRefreshed = { _, _ -> },
        )
        val coordinator = AppUpdateCoordinator(
            appUpdater = gateway,
            transport = transport,
            sseClient = SseStreamClient(transport),
            prefsProvider = { AppPreferences(accessToken = "tok", autoDownloadUpdates = false) },
            scope = scope,
        )
        try {
            gateway.checkResult = Result.success(null)
            coordinator.checkManually()
            waitUntil { coordinator.state.value is UpdateState.UpToDate }
            assertTrue(coordinator.state.value is UpdateState.UpToDate)

            val info = sampleInfo(99999)
            gateway.checkResult = Result.success(info)
            coordinator.checkManually()
            waitUntil { coordinator.state.value is UpdateState.Available }
            assertEquals(99999, (coordinator.state.value as UpdateState.Available).info.buildNumber)

            gateway.checkResult = Result.failure(IllegalStateException("network down"))
            coordinator.checkManually()
            waitUntil { coordinator.state.value is UpdateState.Error }
            assertEquals("network down", (coordinator.state.value as UpdateState.Error).message)
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun `downloadAndInstall guards against concurrent double download and reports permission hint`() {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val gateway = FakeUpdateGateway().apply {
            downloadGate = CompletableDeferred()
            installLaunched = false
        }
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { "https://example.test" },
            tokenProvider = { "tok" },
            refreshTokenProvider = { "" },
            onTokensRefreshed = { _, _ -> },
        )
        val coordinator = AppUpdateCoordinator(
            appUpdater = gateway,
            transport = transport,
            sseClient = SseStreamClient(transport),
            prefsProvider = { AppPreferences(accessToken = "tok", autoDownloadUpdates = true) },
            scope = scope,
        )
        try {
            val info = sampleInfo(99999)
            coordinator.downloadAndInstall(info)
            coordinator.downloadAndInstall(info)
            waitUntil { gateway.downloadCalls.get() == 1 }
            assertEquals(1, gateway.downloadCalls.get())

            val fakeApk = File("/tmp/app-99999.apk")
            gateway.downloadGate!!.complete(Result.success(fakeApk))
            waitUntil { coordinator.state.value is UpdateState.ReadyToInstall }

            val ready = coordinator.state.value as UpdateState.ReadyToInstall
            assertEquals(fakeApk, ready.apkFile)
            assertTrue("When installApk returns false, needsPermissionHint must be true", ready.needsPermissionHint)
            assertEquals(1, gateway.notifiedCount)
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun `startMonitoring subscribes releaseEvents, auto downloads when enabled, and deduplicates repeat builds`() {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val gateway = FakeUpdateGateway().apply {
            checkResult = Result.success(null)
            installLaunched = true
        }
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { "https://example.test" },
            tokenProvider = { "tok" },
            refreshTokenProvider = { "" },
            onTokensRefreshed = { _, _ -> },
        )
        val coordinator = AppUpdateCoordinator(
            appUpdater = gateway,
            transport = transport,
            sseClient = SseStreamClient(transport),
            prefsProvider = { AppPreferences(accessToken = "tok", autoDownloadUpdates = true) },
            scope = scope,
        )
        try {
            coordinator.startMonitoring()
            Thread.sleep(60)

            val incoming = sampleInfo(99999)
            assertTrue(gateway.releaseEvents.tryEmit(incoming))
            waitUntil { coordinator.state.value is UpdateState.ReadyToInstall }

            val ready = coordinator.state.value as UpdateState.ReadyToInstall
            assertEquals(99999, ready.info.buildNumber)
            assertEquals(1, gateway.downloadCalls.get())
            assertEquals(1, gateway.notifiedCount)

            // Re-emitting the same or older build number must be deduplicated by handledAutoUpdateBuild
            gateway.releaseEvents.tryEmit(incoming)
            gateway.releaseEvents.tryEmit(sampleInfo(99998))
            Thread.sleep(100)
            assertEquals(1, gateway.downloadCalls.get())
        } finally {
            coordinator.cancelAll()
            scope.cancel()
        }
    }
}
