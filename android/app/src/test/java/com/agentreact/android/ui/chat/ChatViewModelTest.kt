package com.agentreact.android.ui.chat

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.SseStreamClient
import com.agentreact.android.data.repository.ChatRepository
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * A2 接缝：ChatViewModel 会话加载、流式对话 + 自动标题、HITL 恢复流与异步合规违规替换行为测试。
 */
@OptIn(ExperimentalCoroutinesApi::class)
class ChatViewModelTest {

    private fun createVm(
        server: MockWebServer,
        scope: kotlinx.coroutines.CoroutineScope,
        prefs: AppPreferences = AppPreferences(accessToken = "tok_chat_vm"),
    ): ChatViewModel {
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
        return ChatViewModel(
            chatRepository = ChatRepository(transport, SseStreamClient(transport)),
            prefsProvider = { prefs },
            scope = scope,
        )
    }

    @Test
    fun `SendMessage creates thread, streams tokens and thread_title, and settles cleanly`() = runTest {
        val server = MockWebServer()
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                return when {
                    request.method == "POST" && request.path == "/api/conversations" ->
                        MockResponse().setResponseCode(201).setBody("""{"id":"th_new","title":"新对话","pinned":false}""")
                    request.method == "POST" && request.path == "/api/conversations/th_new/messages:stream" -> {
                        val sse = buildString {
                            append("id: 1-0\nevent: run_start\ndata: {\"run_id\":\"run_1\",\"message_id\":\"m_a1\"}\n\n")
                            append("id: 2-0\nevent: token\ndata: {\"message_id\":\"m_a1\",\"content\":\"你好，\",\"reasoning\":\"分析问题\"}\n\n")
                            append("id: 3-0\nevent: token\ndata: {\"message_id\":\"m_a1\",\"content\":\"世界！\"}\n\n")
                            append("id: 4-0\nevent: thread_title\ndata: {\"thread_id\":\"th_new\",\"title\":\"问候对话\"}\n\n")
                            append("id: 5-0\nevent: done\ndata: {\"status\":\"completed\",\"message_id\":\"m_a1\"}\n\n")
                        }
                        MockResponse().setResponseCode(200)
                            .addHeader("Content-Type", "text/event-stream")
                            .setBody(sse)
                    }
                    request.method == "GET" && request.path == "/api/conversations" ->
                        MockResponse().setResponseCode(200).setBody("""[{"id":"th_new","title":"问候对话","pinned":false}]""")
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        server.start()
        try {
            val vm = createVm(server, this)
            vm.onIntent(ChatIntent.SendMessage(text = "你好", knowledgeBases = emptyList()))

            val deadline = System.currentTimeMillis() + 4000
            while ((vm.state.value.isStreaming || vm.state.value.messages.size < 2 || vm.state.value.messages.last().content != "你好，世界！") && System.currentTimeMillis() < deadline) {
                Thread.sleep(25)
                advanceUntilIdle()
            }

            val st = vm.state.value
            assertFalse(st.isStreaming)
            assertEquals("th_new", st.activeThreadId)
            assertEquals(2, st.messages.size)
            assertEquals("你好", st.messages[0].content)
            assertEquals("你好，世界！", st.messages[1].content)
            assertEquals("分析问题", st.messages[1].reasoning)
            assertTrue(st.threads.any { it.threadId == "th_new" && it.title == "问候对话" })
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `SelectThread loads history and ResolveInterrupt resumes via chat resume`() = runTest {
        val server = MockWebServer()
        var resumeBodyCaptured: String? = null
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                return when {
                    request.method == "GET" && request.path == "/api/conversations/th_hitl/messages" ->
                        if (resumeBodyCaptured == null) {
                            MockResponse().setResponseCode(200).setBody(
                                """{"thread_id":"th_hitl","messages":[{"id":"u1","role":"user","content":"帮我执行"},{"id":"a1","role":"assistant","content":"等待确认"}],"pending_interrupt":{"interrupt_id":"intr_88","kind":"ask_human","title":"请补充参数"}}""",
                            )
                        } else {
                            MockResponse().setResponseCode(200).setBody(
                                """{"thread_id":"th_hitl","messages":[{"id":"u1","role":"user","content":"帮我执行"},{"id":"a1","role":"assistant","content":"等待确认"},{"id":"a2","role":"assistant","content":"已按你的补充完成"}],"pending_interrupt":null}""",
                            )
                        }
                    request.method == "POST" && request.path == "/api/chat/resume" -> {
                        resumeBodyCaptured = request.body.readUtf8()
                        val sse = "id: 1-0\nevent: token\ndata: {\"message_id\":\"a2\",\"content\":\"已按你的补充完成\"}\n\n" +
                            "id: 2-0\nevent: done\ndata: {\"status\":\"completed\",\"message_id\":\"a2\"}\n\n"
                        MockResponse().setResponseCode(200)
                            .addHeader("Content-Type", "text/event-stream")
                            .setBody(sse)
                    }
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        server.start()
        try {
            val vm = createVm(server, this)
            vm.onIntent(ChatIntent.SelectThread("th_hitl"))
            val d1 = System.currentTimeMillis() + 3000
            while (vm.state.value.pendingInterrupt == null && System.currentTimeMillis() < d1) {
                Thread.sleep(25)
                advanceUntilIdle()
            }
            assertNotNull(vm.state.value.pendingInterrupt)
            assertEquals("intr_88", vm.state.value.pendingInterrupt?.interruptId)

            vm.onIntent(ChatIntent.ResolveInterrupt(action = "approve", inputText = "使用方案A"))
            val d2 = System.currentTimeMillis() + 3000
            while ((vm.state.value.isStreaming || resumeBodyCaptured == null || !vm.state.value.messages.any { it.content.contains("已按你的补充完成") }) && System.currentTimeMillis() < d2) {
                Thread.sleep(25)
                advanceUntilIdle()
            }

            assertTrue(resumeBodyCaptured.orEmpty().contains(""""interrupt_id":"intr_88""""))
            assertTrue(resumeBodyCaptured.orEmpty().contains(""""action":"approve""""))
            assertTrue(vm.state.value.messages.any { it.content.contains("已按你的补充完成") })
        } finally {
            server.shutdown()
        }
    }
}
