package com.agentreact.android.ui.settings

import com.agentreact.android.core.audio.VoicePreviewAudioPlayer
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.data.repository.VoiceConfigRepository
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * A3 接缝：VoicePreviewController 试听生命周期（加载 -> 播放 -> 完成/错误/主动停止）行为测试。
 */
class VoicePreviewControllerTest {

    private class FakePreviewPlayer : VoicePreviewAudioPlayer {
        var playCalls = 0
        var stopCalls = 0
        var lastBytesSize = 0
        var lastMediaType = ""
        var onFinishedCallback: (() -> Unit)? = null
        var onErrorCallback: ((String) -> Unit)? = null

        override fun play(
            bytes: ByteArray,
            mediaType: String,
            onFinished: () -> Unit,
            onError: (String) -> Unit,
        ) {
            playCalls += 1
            lastBytesSize = bytes.size
            lastMediaType = mediaType
            onFinishedCallback = onFinished
            onErrorCallback = onError
        }

        override fun stop() {
            stopCalls += 1
        }

        override fun release() {
            stopCalls += 1
        }
    }

    private fun waitUntil(timeoutMs: Long = 3000L, predicate: () -> Boolean) {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (!predicate() && System.currentTimeMillis() < deadline) {
            Thread.sleep(20)
        }
    }

    @Test
    fun `startPreview fetches audio, enters playing state, and clears playingVoiceId on completion`() {
        val server = MockWebServer()
        server.start()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val fakePlayer = FakePreviewPlayer()
        try {
            val wavBytes = byteArrayOf(0x52, 0x49, 0x46, 0x46, 0x10, 0x00, 0x00, 0x00)
            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .addHeader("Content-Type", "audio/wav")
                    .setBody(okio.Buffer().write(wavBytes)),
            )

            val client = OkHttpClient.Builder()
                .connectTimeout(2, TimeUnit.SECONDS)
                .readTimeout(2, TimeUnit.SECONDS)
                .build()
            val transport = AuthorizedHttpTransport(
                baseUrlProvider = { server.url("/").toString().trimEnd('/') },
                tokenProvider = { "tok_prev" },
                refreshTokenProvider = { "" },
                onTokensRefreshed = { _, _ -> },
                httpClient = client,
                streamClient = client,
            )
            var prefs = AppPreferences(speechSpeed = 1.2f)
            val repo = VoiceConfigRepository(
                transport = transport,
                persistAsrId = {},
                currentPrefsProvider = { prefs },
                onLivePrefsUpdated = { fn -> prefs = fn(prefs) },
            )
            val controller = VoicePreviewController(
                voiceConfigRepository = repo,
                previewPlayer = fakePlayer,
                prefsProvider = { prefs },
                scope = scope,
                callbackDispatcher = Dispatchers.IO,
            )

            controller.startPreview(voiceId = "vp_1", isSystem = false, customText = "测试试听")
            waitUntil { controller.state.value.playingVoiceId == "vp_1" }

            assertNull(controller.state.value.loadingVoiceId)
            assertEquals("vp_1", controller.state.value.playingVoiceId)
            assertEquals(1, fakePlayer.playCalls)
            assertEquals(wavBytes.size, fakePlayer.lastBytesSize)
            assertEquals("audio/wav", fakePlayer.lastMediaType)

            fakePlayer.onFinishedCallback?.invoke()
            waitUntil { controller.state.value.playingVoiceId == null }
            assertNull(controller.state.value.playingVoiceId)
            assertNull(controller.state.value.error)
        } finally {
            scope.cancel()
            server.shutdown()
        }
    }

    @Test
    fun `startPreview surfaces error on HTTP 500 and stop clears active state`() {
        val server = MockWebServer()
        server.start()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val fakePlayer = FakePreviewPlayer()
        try {
            server.enqueue(MockResponse().setResponseCode(500).setBody("""{"detail":"tts offline"}"""))
            val client = OkHttpClient.Builder()
                .connectTimeout(2, TimeUnit.SECONDS)
                .readTimeout(2, TimeUnit.SECONDS)
                .build()
            val transport = AuthorizedHttpTransport(
                baseUrlProvider = { server.url("/").toString().trimEnd('/') },
                tokenProvider = { "tok_prev" },
                refreshTokenProvider = { "" },
                onTokensRefreshed = { _, _ -> },
                httpClient = client,
                streamClient = client,
            )
            val repo = VoiceConfigRepository(
                transport = transport,
                persistAsrId = {},
                currentPrefsProvider = { AppPreferences() },
                onLivePrefsUpdated = {},
            )
            val controller = VoicePreviewController(
                voiceConfigRepository = repo,
                previewPlayer = fakePlayer,
                prefsProvider = { AppPreferences() },
                scope = scope,
                callbackDispatcher = Dispatchers.IO,
            )

            controller.startPreview(voiceId = "sys_1", isSystem = true)
            waitUntil { controller.state.value.error != null }
            assertTrue(controller.state.value.error.orEmpty().contains("试听失败"))
            assertEquals(0, fakePlayer.playCalls)

            controller.clearError()
            assertNull(controller.state.value.error)
            controller.stop()
            assertTrue(fakePlayer.stopCalls >= 1)
        } finally {
            scope.cancel()
            server.shutdown()
        }
    }
}
