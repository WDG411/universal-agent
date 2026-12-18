package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/**
 * A1 接缝：AuthRepository 真实 HTTP 契约与会话持久化行为测试（MockWebServer）。
 */
class AuthRepositoryTest {

    private data class Harness(
        val repo: AuthRepository,
        val server: MockWebServer,
        val livePrefs: () -> AppPreferences,
        val savedSessions: MutableList<Triple<String, String, String>>,
        val savedUsernames: MutableList<String>,
        val clearCount: () -> Int,
    )

    private fun createHarness(initialPrefs: AppPreferences = AppPreferences()): Harness {
        val server = MockWebServer()
        server.start()
        var prefs = initialPrefs
        val savedSessions = mutableListOf<Triple<String, String, String>>()
        val savedUsernames = mutableListOf<String>()
        var clears = 0

        val client = OkHttpClient.Builder()
            .connectTimeout(2, TimeUnit.SECONDS)
            .readTimeout(2, TimeUnit.SECONDS)
            .writeTimeout(2, TimeUnit.SECONDS)
            .build()
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { server.url("/").toString().trimEnd('/') },
            tokenProvider = { prefs.accessToken },
            refreshTokenProvider = { prefs.refreshToken },
            onTokensRefreshed = { newAccess, newRefresh ->
                prefs = prefs.copy(
                    accessToken = newAccess,
                    refreshToken = newRefresh.ifBlank { prefs.refreshToken },
                )
            },
            httpClient = client,
            streamClient = client,
        )
        val repo = AuthRepository(
            transport = transport,
            saveSession = { tok, user, ref -> savedSessions.add(Triple(tok, user, ref)) },
            updateStoredUsername = { u -> savedUsernames.add(u) },
            clearStoredSession = { clears += 1 },
            onLivePrefsUpdated = { transform -> prefs = transform(prefs) },
            currentPrefsProvider = { prefs },
        )
        return Harness(
            repo = repo,
            server = server,
            livePrefs = { prefs },
            savedSessions = savedSessions,
            savedUsernames = savedUsernames,
            clearCount = { clears },
        )
    }

    @Test
    fun `login trims username, extracts agent_refresh cookie, and persists session`() = runTest {
        val h = createHarness()
        try {
            h.server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .addHeader("Set-Cookie", "agent_refresh=rt_cookie_999; Path=/; HttpOnly")
                    .setBody(
                        """{"access_token":"at_123","token_type":"bearer","user":{"id":7,"username":"alice","display_name":"Alice","role":"admin","roles":["admin"],"permissions":["console:access"]}}""",
                    ),
            )

            val result = h.repo.login("  alice  ", "Secret#2026")
            val req = h.server.takeRequest(2, TimeUnit.SECONDS)!!

            assertEquals("POST", req.method)
            assertEquals("/api/auth/login", req.path)
            val body = req.body.readUtf8()
            assertTrue("username must be trimmed: $body", body.contains(""""username":"alice""""))
            assertTrue("password must be sent verbatim: $body", body.contains(""""password":"Secret#2026""""))

            assertEquals("at_123", result.response.accessToken)
            assertEquals("rt_cookie_999", result.refreshToken)
            assertEquals("at_123", h.livePrefs().accessToken)
            assertEquals("rt_cookie_999", h.livePrefs().refreshToken)
            assertEquals("alice", h.livePrefs().username)
            assertEquals(listOf(Triple("at_123", "alice", "rt_cookie_999")), h.savedSessions)
        } finally {
            h.server.shutdown()
        }
    }

    @Test
    fun `login throws IOException with HTTP status on 401 and does not persist session`() = runTest {
        val h = createHarness()
        try {
            h.server.enqueue(
                MockResponse()
                    .setResponseCode(401)
                    .setBody("""{"detail":"invalid credentials"}"""),
            )

            try {
                h.repo.login("alice", "wrong")
                fail("Expected IOException on HTTP 401")
            } catch (err: IOException) {
                assertTrue(err.message.orEmpty().contains("401"))
            }
            assertEquals("", h.livePrefs().accessToken)
            assertTrue(h.savedSessions.isEmpty())
        } finally {
            h.server.shutdown()
        }
    }

    @Test
    fun `sendVerificationCode posts trimmed email and parses expires_in`() = runTest {
        val h = createHarness()
        try {
            h.server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setBody("""{"sent":true,"expires_in":300}"""),
            )

            val resp = h.repo.sendVerificationCode("  user@example.com  ")
            val req = h.server.takeRequest(2, TimeUnit.SECONDS)!!

            assertEquals("POST", req.method)
            assertEquals("/api/auth/send-code", req.path)
            assertTrue(req.body.readUtf8().contains(""""email":"user@example.com""""))
            assertTrue(resp.sent)
            assertEquals(300, resp.expiresIn)
        } finally {
            h.server.shutdown()
        }
    }

    @Test
    fun `register defaults blank displayName to username and persists session when token returned`() = runTest {
        val h = createHarness()
        try {
            h.server.enqueue(
                MockResponse()
                    .setResponseCode(201)
                    .addHeader("Set-Cookie", "agent_refresh=rt_reg_1; HttpOnly")
                    .setBody(
                        """{"access_token":"at_reg_1","user":{"id":12,"username":"bob","role":"user"}}""",
                    ),
            )

            val res = h.repo.register(
                username = " bob ",
                displayName = "   ",
                email = " bob@example.com ",
                password = "Password1!",
                verificationCode = " 123456 ",
            )
            val req = h.server.takeRequest(2, TimeUnit.SECONDS)!!

            assertEquals("POST", req.method)
            assertEquals("/api/auth/register", req.path)
            val body = req.body.readUtf8()
            assertTrue(body.contains(""""username":"bob""""))
            assertTrue(body.contains(""""display_name":"bob""""))
            assertTrue(body.contains(""""email":"bob@example.com""""))
            assertTrue(body.contains(""""verification_code":"123456""""))

            assertEquals("at_reg_1", res.response.accessToken)
            assertEquals("rt_reg_1", h.livePrefs().refreshToken)
            assertEquals(1, h.savedSessions.size)
        } finally {
            h.server.shutdown()
        }
    }

    @Test
    fun `updateProfile patches auth me and updates stored username`() = runTest {
        val h = createHarness(AppPreferences(accessToken = "tok_1", username = "old_name"))
        try {
            h.server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setBody("""{"id":7,"username":"new_name","display_name":"new_name","role":"member"}"""),
            )

            val updated = h.repo.updateProfile("  new_name  ")
            val req = h.server.takeRequest(2, TimeUnit.SECONDS)!!

            assertEquals("PATCH", req.method)
            assertEquals("/api/auth/me", req.path)
            assertEquals("Bearer tok_1", req.getHeader("Authorization"))
            assertTrue(req.body.readUtf8().contains(""""display_name":"new_name""""))
            assertEquals("new_name", updated.username)
            assertEquals("new_name", h.livePrefs().username)
            assertEquals(listOf("new_name"), h.savedUsernames)
        } finally {
            h.server.shutdown()
        }
    }

    @Test
    fun `changePassword sends old and new passwords to change-password endpoint`() = runTest {
        val h = createHarness(AppPreferences(accessToken = "tok_1"))
        try {
            h.server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setBody("""{"changed":true,"password_key_version":2}"""),
            )

            val resp = h.repo.changePassword("OldPass1!", "NewPass2@")
            val req = h.server.takeRequest(2, TimeUnit.SECONDS)!!

            assertEquals("POST", req.method)
            assertEquals("/api/auth/change-password", req.path)
            val body = req.body.readUtf8()
            assertTrue(body.contains(""""old_password":"OldPass1!""""))
            assertTrue(body.contains(""""new_password":"NewPass2@""""))
            assertTrue(resp.changed)
            assertEquals(2, resp.passwordKeyVersion)
        } finally {
            h.server.shutdown()
        }
    }

    @Test
    fun `logout sends Authorization and refresh cookie and always clears local session even on 500`() = runTest {
        val h = createHarness(
            AppPreferences(accessToken = "at_live", refreshToken = "rt_live", username = "alice"),
        )
        try {
            h.server.enqueue(MockResponse().setResponseCode(500).setBody("server down"))

            h.repo.logout()
            val req = h.server.takeRequest(2, TimeUnit.SECONDS)
            assertNotNull(req)
            assertEquals("POST", req!!.method)
            assertEquals("/api/auth/logout", req.path)
            assertEquals("Bearer at_live", req.getHeader("Authorization"))
            assertEquals("agent_refresh=rt_live", req.getHeader("Cookie"))

            assertEquals("", h.livePrefs().accessToken)
            assertEquals("", h.livePrefs().refreshToken)
            assertEquals(1, h.clearCount())
        } finally {
            h.server.shutdown()
        }
    }
}
