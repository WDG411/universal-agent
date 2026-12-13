package com.agentreact.android.core.network

import kotlinx.coroutines.flow.take
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.SocketPolicy
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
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
    fun `streamOnce parses id, retry, and single or multi-line data frames accurately`() = runTest {
        val ssePayload = buildString {
            append(": keep-alive comment\n\n")
            append("id: 1700000000000-0\n")
            append("retry: 1500\n")
            append("event: token\n")
            append("data: {\"content\":\"你好\"}\n\n")
            append("id: 1700000000001-0\n")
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
        assertEquals(SseFrame("token", "{\"content\":\"你好\"}", id = "1700000000000-0", retryMs = 1500L), frames[0])
        assertEquals(SseFrame("multi", "line1\nline2", id = "1700000000001-0"), frames[1])
        assertEquals(SseFrame("message", "default-event-payload"), frames[2])
    }

    @Test
    fun `streamResumable reconnects with Last-Event-ID after mid-stream disconnect without dropping frames`() = runTest {
        // 首次连接下发前两帧后在半途异常断连（setBody 之后覆盖更大的 Content-Length，触发非正常断流 IOException）
        val firstChunk = buildString {
            append("id: 1700000000000-0\n")
            append("event: token\n")
            append("data: {\"content\":\"第一段\"}\n\n")
            append("id: 1700000000001-0\n")
            append("event: token\n")
            append("data: {\"content\":\"第二段\"}\n\n")
        }
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "text/event-stream")
                .setBody(firstChunk)
                .setHeader("Content-Length", (firstChunk.toByteArray().size + 512).toString())
                .setSocketPolicy(SocketPolicy.DISCONNECT_AT_END),
        )
        // 重连后续传剩余帧并正常结束
        val secondChunk = buildString {
            append("id: 1700000000002-0\n")
            append("event: token\n")
            append("data: {\"content\":\"第三段\"}\n\n")
            append("id: 1700000000003-0\n")
            append("event: done\n")
            append("data: {\"status\":\"ok\"}\n\n")
        }
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "text/event-stream")
                .setBody(secondChunk),
        )

        val reconnectLog = mutableListOf<Pair<Int, String?>>()
        val frames = sseClient.streamResumable(
            maxRetries = 2,
            initialBackoffMs = 10L,
            maxBackoffMs = 50L,
            onReconnect = { attempt, lastId, _ -> reconnectLog += attempt to lastId },
        ) {
            Request.Builder()
                .url(server.url("/api/chat/stream"))
                .get()
                .build()
        }.toList()

        assertEquals(4, frames.size)
        assertEquals("1700000000000-0", frames[0].id)
        assertEquals("1700000000001-0", frames[1].id)
        assertEquals("1700000000002-0", frames[2].id)
        assertEquals("done", frames[3].event)

        assertEquals(1, reconnectLog.size)
        assertEquals(1 to "1700000000001-0", reconnectLog[0])

        val req1 = server.takeRequest()
        val req2 = server.takeRequest()
        assertNull(req1.getHeader("Last-Event-ID"))
        assertEquals("1700000000001-0", req2.getHeader("Last-Event-ID"))
    }

    @Test
    fun `subscribeWithBackoff reconnects with Last-Event-ID and delivers subsequent frame`() = runTest {
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "text/event-stream")
                .setBody("id: 1700000000100-0\nevent: release\ndata: {\"build_number\":41}\n\n"),
        )
        server.enqueue(MockResponse().setResponseCode(500).setBody("temporary failure"))
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "text/event-stream")
                .setBody("id: 1700000000101-0\nevent: release\ndata: {\"build_number\":42}\n\n"),
        )

        val frames = sseClient.subscribeWithBackoff(
            initialBackoffMs = 15L,
            maxBackoffMs = 40L,
        ) {
            Request.Builder()
                .url(server.url("/api/app/android-release/events"))
                .get()
                .build()
        }.take(2).toList()

        assertEquals(2, frames.size)
        assertEquals("1700000000100-0", frames[0].id)
        assertEquals("1700000000101-0", frames[1].id)
        assertEquals(3, server.requestCount)

        val req1 = server.takeRequest()
        val req2 = server.takeRequest()
        val req3 = server.takeRequest()
        assertNull(req1.getHeader("Last-Event-ID"))
        assertEquals("1700000000100-0", req2.getHeader("Last-Event-ID"))
        assertEquals("1700000000100-0", req3.getHeader("Last-Event-ID"))
    }
}
