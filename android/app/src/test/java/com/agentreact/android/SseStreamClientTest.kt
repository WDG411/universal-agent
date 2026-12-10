package com.agentreact.android.core.network

import kotlinx.coroutines.flow.take
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test

class SseStreamClientTest {

    private lateinit var server: MockWebServer
    private lateinit var transport: AuthorizedHttpTransport
    private lateinit var sseClient: SseStreamClient

    @Before
    fun setUp() {
        server = MockWebServer()
        server.start()
        val baseUrl = server.url("/").toString().trimEnd('/')
        transport = AuthorizedHttpTransport(
            baseUrlProvider = { baseUrl },
            tokenProvider = { "test-access-token" },
            refreshTokenProvider = { "" },
            onTokensRefreshed = { _, _ -> },
            httpClient = OkHttpClient.Builder().build(),
        )
        sseClient = SseStreamClient(transport)
    }

    @After
    fun tearDown() {
        server.shutdown()
    }

    @Test
    fun `streamOnce parses single and multi-line data frames accurately`() = runTest {
        val ssePayload = buildString {
            append(": keep-alive comment\n\n")
            append("event: token\n")
            append("data: {\"content\":\"你好\"}\n\n")
            append("event: multi\n")
            append("data: line1\n")
            append("data: line2\n\n")
            append("data: default-event-payload\n\n")
        }
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "text/event-stream")
                .setBody(ssePayload),
        )

        val frames = sseClient.streamOnce {
            Request.Builder()
                .url(server.url("/api/chat/stream"))
                .get()
                .build()
        }.toList()

        assertEquals(3, frames.size)
        assertEquals(SseFrame("token", "{\"content\":\"你好\"}"), frames[0])
        assertEquals(SseFrame("multi", "line1\nline2"), frames[1])
        assertEquals(SseFrame("message", "default-event-payload"), frames[2])
    }

    @Test
    fun `subscribeWithBackoff reconnects after error and delivers subsequent frame`() = runTest {
        server.enqueue(MockResponse().setResponseCode(500).setBody("temporary failure"))
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "text/event-stream")
                .setBody("event: release\ndata: {\"build_number\":42}\n\n"),
        )

        val frames = sseClient.subscribeWithBackoff(
            initialBackoffMs = 20L,
            maxBackoffMs = 50L,
        ) {
            Request.Builder()
                .url(server.url("/api/app/android-release/events"))
                .get()
                .build()
        }.take(1).toList()

        assertEquals(1, frames.size)
        assertEquals(SseFrame("release", "{\"build_number\":42}"), frames[0])
        assertEquals(2, server.requestCount)
    }
}
