package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.ChatResumeRequest
import com.agentreact.android.core.network.ChatSseEvent
import com.agentreact.android.core.network.ChatStreamRequest
import com.agentreact.android.core.network.ResumeDecisionPayload
import com.agentreact.android.core.network.SseStreamClient
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * A2 接缝：ChatRepository RESTful 会话路由、SSE 流式对话、HITL 恢复与合规订阅真实契约测试。
 */
class ChatRepositoryTest {

    private fun createRepo(server: MockWebServer): ChatRepository {
        val client = OkHttpClient.Builder()
            .connectTimeout(2, TimeUnit.SECONDS)
            .readTimeout(2, TimeUnit.SECONDS)
            .writeTimeout(2, TimeUnit.SECONDS)
            .build()
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { server.url("/").toString().trimEnd('/') },
            tokenProvider = { "tok_chat" },
            refreshTokenProvider = { "" },
            onTokensRefreshed = { _, _ -> },
            httpClient = client,
            streamClient = client,
        )
        return ChatRepository(transport, SseStreamClient(transport))
    }

    @Test
    fun `thread CRUD hits canonical conversations routes and encodes payloads`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = createRepo(server)
            server.enqueue(
                MockResponse().setResponseCode(200)
                    .setBody("""[{"id":"t-1","title":"会话1","pinned":false}]"""),
            )
            server.enqueue(
                MockResponse().setResponseCode(201)
                    .setBody("""{"id":"t-2","title":"新对话","pinned":false}"""),
            )
            server.enqueue(
                MockResponse().setResponseCode(200)
                    .setBody("""{"id":"t-2","title":"改名后","pinned":false}"""),
            )
            server.enqueue(
                MockResponse().setResponseCode(200)
                    .setBody("""{"id":"t-2","title":"改名后","pinned":true}"""),
            )
            server.enqueue(MockResponse().setResponseCode(204))

            val list = repo.listThreads()
            assertEquals(1, list.size)
            assertEquals("t-1", list[0].threadId)

            val created = repo.createThread("新对话")
            assertEquals("t-2", created.threadId)

            val renamed = repo.renameThread("t-2", "  改名后  ")
            assertEquals("改名后", renamed.title)

            val pinned = repo.pinThread("t-2", true)
            assertTrue(pinned.isPinned)

            repo.deleteThread("t-2")

            val r1 = server.takeRequest(2, TimeUnit.SECONDS)!!
            assertEquals("GET", r1.method)
            assertEquals("/api/conversations", r1.path)

            val r2 = server.takeRequest(2, TimeUnit.SECONDS)!!
            assertEquals("POST", r2.method)
            assertEquals("/api/conversations", r2.path)

            val r3 = server.takeRequest(2, TimeUnit.SECONDS)!!
            assertEquals("PATCH", r3.method)
            assertEquals("/api/conversations/t-2", r3.path)
            assertEquals("""{"title":"改名后"}""", r3.body.readUtf8())

            val r4 = server.takeRequest(2, TimeUnit.SECONDS)!!
            assertEquals("PATCH", r4.method)
            assertEquals("/api/conversations/t-2", r4.path)
            assertEquals("""{"pinned":true}""", r4.body.readUtf8())

            val r5 = server.takeRequest(2, TimeUnit.SECONDS)!!
            assertEquals("DELETE", r5.method)
            assertEquals("/api/conversations/t-2", r5.path)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `fetchThreadStateJson hits chat-thread state query endpoint`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = createRepo(server)
            server.enqueue(
                MockResponse().setResponseCode(200)
                    .setBody("""{"thread_id":"th_9","status":"completed","visited_nodes":["llm_stream"]}"""),
            )

            val pretty = repo.fetchThreadStateJson("th_9")
            val req = server.takeRequest(2, TimeUnit.SECONDS)!!

            assertEquals("GET", req.method)
            assertEquals("/api/chat-thread/state?thread_id=th_9", req.path)
            assertTrue(pretty.contains(""""thread_id": "th_9""""))
            assertTrue(pretty.contains(""""llm_stream""""))
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `fetchThreadMessages handles both array and object response shapes`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = createRepo(server)
            server.enqueue(
                MockResponse().setResponseCode(200)
                    .setBody("""[{"id":"m1","role":"user","content":"hi"}]"""),
            )
            server.enqueue(
                MockResponse().setResponseCode(200)
                    .setBody("""{"thread_id":"t-2","messages":[{"id":"m2","role":"assistant","content":"hello","reasoning":"think"}]}"""),
            )

            val arrResp = repo.fetchThreadMessages("t-1")
            assertEquals("t-1", arrResp.threadId)
            assertEquals(1, arrResp.messages.size)
            assertEquals("hi", arrResp.messages[0].content)

            val objResp = repo.fetchThreadMessages("t-2")
            assertEquals("t-2", objResp.threadId)
            assertEquals("think", objResp.messages[0].reasoning)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `streamChat passes models map with normal precedence and decodes SSE lifecycle`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = createRepo(server)
            val sseBody = buildString {
                append("id: 1-0\nevent: run_start\ndata: {\"run_id\":\"run_1\",\"message_id\":\"msg_1\"}\n\n")
                append("id: 2-0\nevent: token\ndata: {\"content\":\"你好\",\"reasoning\":\"先想一下\"}\n\n")
                append("id: 3-0\nevent: thread_title\ndata: {\"thread_id\":\"t-1\",\"title\":\"自动标题\"}\n\n")
                append("id: 4-0\nevent: done\ndata: {\"status\":\"completed\",\"message_id\":\"msg_1\"}\n\n")
            }
            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .addHeader("Content-Type", "text/event-stream")
                    .setBody(sseBody),
            )

            val events = repo.streamChat(
                ChatStreamRequest(
                    threadId = "t-1",
                    message = "测试消息",
                    models = mapOf("normal" to "m_normal", "chitchat" to "m_fast"),
                    kbIds = emptyList(),
                ),
            ).toList()

            val req = server.takeRequest(2, TimeUnit.SECONDS)!!
            assertEquals("POST", req.method)
            assertEquals("/api/conversations/t-1/messages:stream", req.path)
            val body = req.body.readUtf8()
            assertTrue("model_id must pick 'normal' first: $body", body.contains(""""model_id":"m_normal""""))
            assertTrue("full models map must be forwarded: $body", body.contains(""""chitchat":"m_fast""""))

            assertEquals(4, events.size)
            assertTrue(events[0] is ChatSseEvent.RunStart)
            val tok = events[1] as ChatSseEvent.Token
            assertEquals("你好", tok.content)
            assertEquals("先想一下", tok.reasoning)
            val title = events[2] as ChatSseEvent.ThreadTitle
            assertEquals("自动标题", title.title)
            val done = events[3] as ChatSseEvent.Done
            assertEquals("completed", done.status)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `resumeChat posts to chat resume and decodes resumed stream`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = createRepo(server)
            val sseBody = "id: 1-0\nevent: token\ndata: {\"content\":\"已批准继续\"}\n\n" +
                "id: 2-0\nevent: done\ndata: {\"status\":\"completed\",\"message_id\":\"msg_2\"}\n\n"
            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .addHeader("Content-Type", "text/event-stream")
                    .setBody(sseBody),
            )

            val events = repo.resumeChat(
                ChatResumeRequest(
                    threadId = "t-1",
                    interruptId = "intr_1",
                    decision = ResumeDecisionPayload(
                        action = "approve",
                        data = mapOf("note" to "确认执行"),
                    ),
                ),
            ).toList()

            val req = server.takeRequest(2, TimeUnit.SECONDS)!!
            assertEquals("POST", req.method)
            assertEquals("/api/chat/resume", req.path)
            val body = req.body.readUtf8()
            assertTrue(body.contains(""""interrupt_id":"intr_1""""))
            assertTrue(body.contains(""""action":"approve""""))
            assertEquals(2, events.size)
            assertEquals("已批准继续", (events[0] as ChatSseEvent.Token).content)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `subscribeComplianceEvents connects to chat events and decodes compliance_violation`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = createRepo(server)
            val sseBody = "id: 10-0\nevent: compliance_violation\ndata: {\"thread_id\":\"t-1\",\"message_id\":\"msg_9\",\"notice\":\"内容触发合规审核\",\"violated_rules\":[\"privacy\"]}\n\n"
            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .addHeader("Content-Type", "text/event-stream")
                    .setBody(sseBody),
            )

            val violation = repo.subscribeComplianceEvents().first()
            val req = server.takeRequest(2, TimeUnit.SECONDS)!!

            assertEquals("GET", req.method)
            assertEquals("/api/chat/events", req.path)
            assertEquals("t-1", violation.threadId)
            assertEquals("msg_9", violation.messageId)
            assertEquals("内容触发合规审核", violation.notice)
            assertEquals(listOf("privacy"), violation.violatedRules)
        } finally {
            server.shutdown()
        }
    }
}
