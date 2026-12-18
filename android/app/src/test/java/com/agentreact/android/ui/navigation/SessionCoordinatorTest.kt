package com.agentreact.android.ui.navigation

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.data.repository.AdminConsoleRepository
import com.agentreact.android.data.repository.AuthRepository
import com.agentreact.android.data.repository.KnowledgeRepository
import com.agentreact.android.data.repository.ModelConsoleRepository
import com.agentreact.android.data.repository.VoiceConfigRepository
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * A1 + A3 接缝：SessionCoordinator 登录、RBAC 控制台权限、401 全局过期清会话、以及克隆音色新增/删除刷新行为测试。
 */
class SessionCoordinatorTest {

    private fun waitUntil(timeoutMs: Long = 4000L, predicate: () -> Boolean) {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (!predicate() && System.currentTimeMillis() < deadline) {
            Thread.sleep(20)
        }
    }

    @Test
    fun `login unlocks admin console, 401 session expiration clears user and invokes onSessionCleared`() {
        val server = MockWebServer()
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                return when (request.path) {
                    "/api/auth/login" -> MockResponse()
                        .setResponseCode(200)
                        .addHeader("Set-Cookie", "agent_refresh=rt_1; HttpOnly")
                        .setBody(
                            """{"access_token":"at_1","user":{"id":1,"username":"boss","role":"admin","roles":["admin"],"permissions":["console:access"]}}""",
                        )
                    "/api/auth/me" -> MockResponse().setResponseCode(200)
                        .setBody("""{"id":1,"username":"boss","role":"admin","roles":["admin"],"permissions":["console:access"]}""")
                    "/api/meta/models" -> MockResponse().setResponseCode(200).setBody("""{"roles":{},"role_options":[]}""")
                    "/api/announcements" -> MockResponse().setResponseCode(200).setBody("""[]""")
                    "/api/voice/config" -> MockResponse().setResponseCode(200)
                        .setBody("""{"asr_models":[],"tts_models":[],"system_voices":[],"voices":[]}""")
                    "/api/knowledge/status" -> MockResponse().setResponseCode(200).setBody("""{"enabled":false}""")
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        server.start()
        val ioScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        var prefs = AppPreferences()
        var afterLoginCalls = 0
        var sessionClearedCalls = 0

        val client = OkHttpClient.Builder()
            .connectTimeout(2, TimeUnit.SECONDS)
            .readTimeout(2, TimeUnit.SECONDS)
            .writeTimeout(2, TimeUnit.SECONDS)
            .build()
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { server.url("/").toString().trimEnd('/') },
            tokenProvider = { prefs.accessToken },
            refreshTokenProvider = { prefs.refreshToken },
            onTokensRefreshed = { a, r -> prefs = prefs.copy(accessToken = a, refreshToken = r) },
            httpClient = client,
            streamClient = client,
        )
        val authRepo = AuthRepository(
            transport = transport,
            saveSession = { _, _, _ -> },
            updateStoredUsername = {},
            clearStoredSession = {},
            onLivePrefsUpdated = { fn -> prefs = fn(prefs) },
            currentPrefsProvider = { prefs },
        )
        val voiceRepo = VoiceConfigRepository(
            transport = transport,
            persistAsrId = {},
            currentPrefsProvider = { prefs },
            onLivePrefsUpdated = { fn -> prefs = fn(prefs) },
        )
        val coordinator = SessionCoordinator(
            transport = transport,
            pruneSelectedModels = {},
            authRepository = authRepo,
            knowledgeRepository = KnowledgeRepository(transport),
            modelConsoleRepository = ModelConsoleRepository(transport),
            adminConsoleRepository = AdminConsoleRepository(transport),
            voiceConfigRepository = voiceRepo,
            prefsProvider = { prefs },
            scope = ioScope,
            onAfterLoginSuccess = { afterLoginCalls += 1 },
            onSessionCleared = { sessionClearedCalls += 1 },
        )

        try {
            // Give init collector a moment to subscribe to sessionExpiredEvents
            Thread.sleep(50)
            coordinator.login("boss", "Pass#2026")
            waitUntil { coordinator.state.value.currentUser != null && afterLoginCalls == 1 }

            assertNull("loginError should be null: ${coordinator.state.value.loginError}", coordinator.state.value.loginError)
            assertTrue(coordinator.state.value.canAccessConsole)
            assertEquals("at_1", prefs.accessToken)
            assertEquals(1, afterLoginCalls)

            // Trigger global 401 session expiration event
            transport.notifySessionExpired()
            waitUntil { sessionClearedCalls == 1 && coordinator.state.value.currentUser == null }

            assertNull(coordinator.state.value.currentUser)
            assertFalse(coordinator.state.value.canAccessConsole)
            assertEquals("", prefs.accessToken)
            assertTrue(coordinator.state.value.loginError.orEmpty().contains("过期"))
        } finally {
            ioScope.cancel()
            server.shutdown()
        }
    }

    @Test
    fun `enrollVoiceProfile and deleteVoiceProfile refresh voiceConfig and report status`() {
        val server = MockWebServer()
        var enrolled = false
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                return when (request.path) {
                    "/api/voice/enroll" -> {
                        enrolled = true
                        MockResponse().setResponseCode(201).setBody(
                            """{"id":"vp_99","model_id":"local:cosyvoice2:u1_99","name":"自定义音色A","status":"ready","is_local":true}""",
                        )
                    }
                    "/api/voice/delete" -> {
                        enrolled = false
                        MockResponse().setResponseCode(200).setBody("""{"ok":true,"deleted":true}""")
                    }
                    "/api/voice/config" -> {
                        val voicesJson = if (enrolled) {
                            """[{"id":"vp_99","model_id":"local:cosyvoice2:u1_99","name":"自定义音色A","status":"ready","is_local":true}]"""
                        } else {
                            "[]"
                        }
                        MockResponse().setResponseCode(200).setBody(
                            """{"asr_models":[],"tts_models":[],"system_voices":[],"voices":$voicesJson}""",
                        )
                    }
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        server.start()
        val ioScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        var prefs = AppPreferences(accessToken = "tok_voice_coord")
        val client = OkHttpClient.Builder()
            .connectTimeout(2, TimeUnit.SECONDS)
            .readTimeout(2, TimeUnit.SECONDS)
            .writeTimeout(2, TimeUnit.SECONDS)
            .build()
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { server.url("/").toString().trimEnd('/') },
            tokenProvider = { prefs.accessToken },
            refreshTokenProvider = { "" },
            onTokensRefreshed = { _, _ -> },
            httpClient = client,
            streamClient = client,
        )
        val coordinator = SessionCoordinator(
            transport = transport,
            pruneSelectedModels = {},
            authRepository = AuthRepository(
                transport = transport,
                saveSession = { _, _, _ -> },
                updateStoredUsername = {},
                clearStoredSession = {},
                onLivePrefsUpdated = { fn -> prefs = fn(prefs) },
                currentPrefsProvider = { prefs },
            ),
            knowledgeRepository = KnowledgeRepository(transport),
            modelConsoleRepository = ModelConsoleRepository(transport),
            adminConsoleRepository = AdminConsoleRepository(transport),
            voiceConfigRepository = VoiceConfigRepository(
                transport = transport,
                persistAsrId = {},
                currentPrefsProvider = { prefs },
                onLivePrefsUpdated = { fn -> prefs = fn(prefs) },
            ),
            prefsProvider = { prefs },
            scope = ioScope,
            onAfterLoginSuccess = {},
            onSessionCleared = {},
        )

        try {
            var createdId: String? = null
            var enrollErr: String? = null
            coordinator.enrollVoiceProfile(
                name = "自定义音色A",
                refText = "测试台词",
                fileName = "ref.wav",
                mimeType = "audio/wav",
                bytes = "RIFFxxxxWAVE".toByteArray(),
                onSuccess = { id -> createdId = id },
                onError = { e -> enrollErr = e },
            )
            waitUntil { createdId != null || enrollErr != null }
            assertNull("enroll error: $enrollErr", enrollErr)
            assertEquals("vp_99", createdId)
            assertTrue(coordinator.state.value.voiceConfig?.voices?.any { it.id == "vp_99" } == true)

            var deleted = false
            var deleteErr: String? = null
            coordinator.deleteVoiceProfile(
                voiceId = "vp_99",
                onSuccess = { deleted = true },
                onError = { e -> deleteErr = e },
            )
            waitUntil { deleted || deleteErr != null }
            assertNull("delete error: $deleteErr", deleteErr)
            assertTrue(deleted)
            assertTrue(coordinator.state.value.voiceConfig?.voices?.isEmpty() == true)
        } finally {
            ioScope.cancel()
            server.shutdown()
        }
    }
}
