package com.agentreact.android.core.network

import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.encodeToString
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.IOException
import java.util.concurrent.TimeUnit

class AuthorizedHttpTransportTest {

    private fun createTransport(
        baseUrl: String,
        accessToken: () -> String,
        refreshToken: () -> String,
        onRefreshed: (String, String) -> Unit = { _, _ -> },
    ): AuthorizedHttpTransport {
        val client = OkHttpClient.Builder()
            .connectTimeout(2, TimeUnit.SECONDS)
            .readTimeout(2, TimeUnit.SECONDS)
            .writeTimeout(2, TimeUnit.SECONDS)
            .build()
        return AuthorizedHttpTransport(
            baseUrlProvider = { baseUrl },
            tokenProvider = accessToken,
            refreshTokenProvider = refreshToken,
            onTokensRefreshed = onRefreshed,
            httpClient = client,
            streamClient = client,
        )
    }

    @Test
    fun `json serializer encodes default smtp_port 465 and published true`() {
        val transport = createTransport(
            baseUrl = "https://example.test",
            accessToken = { "tok" },
            refreshToken = { "ref" },
        )

        val createMailJson = transport.json.encodeToString(
            CreateMailAccountRequest(
                name = "QQ SMTP",
                smtpHost = "smtp.qq.com",
                username = "user@qq.com",
                password = "secret",
                fromEmail = "user@qq.com",
            ),
        )
        assertTrue("CreateMailAccountRequest must include default smtp_port=465: $createMailJson", createMailJson.contains("\"smtp_port\":465"))
        assertTrue("CreateMailAccountRequest must include default use_tls=true: $createMailJson", createMailJson.contains("\"use_tls\":true"))

        val updateMailJson = transport.json.encodeToString(
            UpdateMailAccountRequest(
                id = "m-1",
                name = "QQ SMTP",
                smtpHost = "smtp.qq.com",
                username = "user@qq.com",
                fromEmail = "user@qq.com",
            ),
        )
        assertTrue("UpdateMailAccountRequest must include default smtp_port=465: $updateMailJson", updateMailJson.contains("\"smtp_port\":465"))

        val createAnnouncementJson = transport.json.encodeToString(
            CreateAnnouncementRequest(
                title = "Maintenance",
                content = "Tonight",
            ),
        )
        assertTrue("CreateAnnouncementRequest must include default published=true: $createAnnouncementJson", createAnnouncementJson.contains("\"published\":true"))

        val updateAnnouncementJson = transport.json.encodeToString(
            UpdateAnnouncementRequest(
                id = "a-1",
                title = "Maintenance",
                content = "Updated",
            ),
        )
        assertTrue("UpdateAnnouncementRequest must include default published=true: $updateAnnouncementJson", updateAnnouncementJson.contains("\"published\":true"))
    }

    @Test
    fun `refreshSessionBlocking returns Refreshed on 200 and retries authorized request`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            var access = "expired-token"
            var refresh = "old-refresh"
            val transport = createTransport(
                baseUrl = server.url("").toString().trimEnd('/'),
                accessToken = { access },
                refreshToken = { refresh },
                onRefreshed = { newAccess, newRefresh ->
                    access = newAccess
                    refresh = newRefresh
                },
            )

            server.enqueue(MockResponse().setResponseCode(401))
            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .addHeader("Set-Cookie", "agent_refresh=rotated-refresh; Path=/; HttpOnly")
                    .setBody("""{"access_token":"fresh-token","token_type":"bearer"}"""),
            )
            server.enqueue(MockResponse().setResponseCode(200).setBody("""{"ok":true}"""))

            val expiredEvent = async(start = CoroutineStart.UNDISPATCHED) {
                withTimeoutOrNull(150L) { transport.sessionExpiredEvents.first() }
            }

            transport.executeAuthorized { transport.buildAuthorizedGetRequest("/ping") }.use { resp ->
                assertEquals(200, resp.code)
                assertEquals("""{"ok":true}""", resp.body?.string())
            }

            assertEquals("fresh-token", access)
            assertEquals("rotated-refresh", refresh)
            assertNull("Successful refresh must not emit sessionExpiredEvents", expiredEvent.await())
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `refreshSessionBlocking returns Unauthorized on 401 and emits sessionExpiredEvents`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val transport = createTransport(
                baseUrl = server.url("").toString().trimEnd('/'),
                accessToken = { "expired-token" },
                refreshToken = { "revoked-refresh" },
            )

            server.enqueue(MockResponse().setResponseCode(401))
            server.enqueue(MockResponse().setResponseCode(401).setBody("""{"detail":"invalid refresh"}"""))

            val expiredEvent = async(start = CoroutineStart.UNDISPATCHED) {
                withTimeoutOrNull(500L) { transport.sessionExpiredEvents.first() }
            }

            var thrown: IOException? = null
            try {
                transport.executeAuthorized { transport.buildAuthorizedGetRequest("/ping") }.close()
            } catch (err: IOException) {
                thrown = err
            }

            assertNotNull(thrown)
            assertNotNull("401 on /auth/refresh must emit sessionExpiredEvents", expiredEvent.await())
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `refreshSessionBlocking returns Unauthorized on 403`() {
        val server = MockWebServer()
        server.start()
        try {
            val transport = createTransport(
                baseUrl = server.url("").toString().trimEnd('/'),
                accessToken = { "expired-token" },
                refreshToken = { "revoked-refresh" },
            )
            server.enqueue(MockResponse().setResponseCode(403))

            val result = transport.refreshSessionBlocking("expired-token")
            assertEquals(RefreshResult.Unauthorized, result)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `refreshSessionBlocking returns NetworkError on 503 or IO failure without emitting sessionExpiredEvents`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val transport = createTransport(
                baseUrl = server.url("").toString().trimEnd('/'),
                accessToken = { "expired-token" },
                refreshToken = { "valid-refresh" },
            )

            server.enqueue(MockResponse().setResponseCode(401))
            server.enqueue(MockResponse().setResponseCode(503).setBody("Service Unavailable"))

            val expiredEvent = async(start = CoroutineStart.UNDISPATCHED) {
                withTimeoutOrNull(150L) { transport.sessionExpiredEvents.first() }
            }

            var thrown: IOException? = null
            try {
                transport.executeAuthorized { transport.buildAuthorizedGetRequest("/ping") }.close()
            } catch (err: IOException) {
                thrown = err
            }

            assertNotNull(thrown)
            assertNull("503 during refresh must NOT emit sessionExpiredEvents", expiredEvent.await())
        } finally {
            server.shutdown()
        }

        // Server is now shut down -> connection refused IOException
        val offlineTransport = createTransport(
            baseUrl = "http://127.0.0.1:1",
            accessToken = { "expired-token" },
            refreshToken = { "valid-refresh" },
        )
        assertEquals(RefreshResult.NetworkError, offlineTransport.refreshSessionBlocking("expired-token"))
    }

    @Test
    fun `getBytes rejects HTTP 202 processing JSON and accepts HTTP 200 audio bytes`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val transport = createTransport(
                baseUrl = server.url("").toString().trimEnd('/'),
                accessToken = { "valid-token" },
                refreshToken = { "valid-refresh" },
            )

            server.enqueue(
                MockResponse()
                    .setResponseCode(202)
                    .setHeader("Content-Type", "application/json")
                    .setBody("""{"error":"RECORDING_PROCESSING","message":"通话录音正在转码归档中，请稍候"}"""),
            )
            var thrown: IOException? = null
            try {
                transport.getBytes("/pstn/calls/c1/recording")
            } catch (err: IOException) {
                thrown = err
            }
            assertNotNull("HTTP 202 JSON must be rejected by getBytes", thrown)
            assertEquals(true, thrown?.message?.contains("HTTP 202"))

            val audioPayload = byteArrayOf(0x00, 0x00, 0x00, 0x18, 0x66, 0x74, 0x79, 0x70)
            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("Content-Type", "audio/mp4")
                    .setBody(okio.Buffer().write(audioPayload)),
            )
            val (bytes, mediaType) = transport.getBytes("/pstn/calls/c1/recording")
            assertEquals("audio/mp4", mediaType)
            assertEquals(audioPayload.size, bytes.size)
        } finally {
            server.shutdown()
        }
    }
}
