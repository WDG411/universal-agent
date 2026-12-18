package com.agentreact.android.ui.console

import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.SecretTransportManager
import com.agentreact.android.data.repository.AdminConsoleRepository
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
 * A6 接缝：ConsoleViewModel 多 Tab 加载、SEC-02 密钥解密回显、提示词草稿与错误提示行为测试。
 */
@OptIn(ExperimentalCoroutinesApi::class)
class ConsoleViewModelTest {

    private fun createRepo(server: MockWebServer): AdminConsoleRepository {
        val client = OkHttpClient.Builder()
            .connectTimeout(2, TimeUnit.SECONDS)
            .readTimeout(2, TimeUnit.SECONDS)
            .writeTimeout(2, TimeUnit.SECONDS)
            .build()
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { server.url("/").toString().trimEnd('/') },
            tokenProvider = { "tok_console_vm" },
            refreshTokenProvider = { "" },
            onTokensRefreshed = { _, _ -> },
            httpClient = client,
            streamClient = client,
        )
        return AdminConsoleRepository(transport)
    }

    @Test
    fun `loadTab populates analytics, users with SEC-02 decryption, roles, prompts, mail, announcements, and TTS`() = runTest {
        val server = MockWebServer()
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val path = request.path.orEmpty()
                return when {
                    path.startsWith("/api/console/analytics/overview") -> MockResponse().setResponseCode(200).setBody(
                        """{"days":7,"generated_at":"2026-12-18T00:00:00Z","realtime":{"online_users_5m":3,"today_dau":8,"today_chat_runs":21,"today_api_requests":120,"active_sessions":4,"redis_connected":true},"totals":{"total_users":12,"active_users":11,"total_threads":30,"total_runs":88}}""",
                    )
                    path == "/api/admin/users" -> {
                        val pub = request.getHeader(SecretTransportManager.HEADER_CLIENT_PUBKEY)
                            ?: return MockResponse().setResponseCode(400)
                        val sealed = SecretTransportManager.sealEnvelopeWithSpki(pub, "AdminPass#1")
                        MockResponse().setResponseCode(200).setBody(
                            """[{"id":1,"username":"root","display_name":"Root","email":"r@local.test","status":"active","is_active":true,"role":"admin","roles":["admin"],"password":"$sealed"}]""",
                        )
                    }
                    path == "/api/admin/roles" -> MockResponse().setResponseCode(200).setBody(
                        """[{"code":"admin","name":"管理员","description":"全权限","is_system":true,"permissions":["console:access"],"user_count":1}]""",
                    )
                    path == "/api/console/permissions" -> MockResponse().setResponseCode(200).setBody(
                        """[{"code":"console:access","name":"访问控制台","group":"console","description":"允许进入控制台"}]""",
                    )
                    path == "/api/console/prompts" -> MockResponse().setResponseCode(200).setBody(
                        """[{"key":"chat_system","name":"对话系统提示词","content":"你是智能助手","default_content":"默认","version":2}]""",
                    )
                    path == "/api/admin/mail-accounts" -> {
                        val pub = request.getHeader(SecretTransportManager.HEADER_CLIENT_PUBKEY)
                            ?: return MockResponse().setResponseCode(400)
                        val sealed = SecretTransportManager.sealEnvelopeWithSpki(pub, "SmtpCode#9")
                        MockResponse().setResponseCode(200).setBody(
                            """[{"id":"m1","name":"Primary","smtp_host":"mail.local.test","smtp_port":465,"use_tls":true,"username":"a@local.test","password":"$sealed","from_email":"a@local.test","enabled":true,"priority":1}]""",
                        )
                    }
                    path == "/api/admin/announcements" -> MockResponse().setResponseCode(200).setBody(
                        """[{"id":"a1","title":"公告1","content":"内容","level":"info","published":true}]""",
                    )
                    path == "/api/console/tts/engines" -> MockResponse().setResponseCode(200).setBody(
                        """{"active_engine":"qwen3_tts","service_active":true,"engines":[{"id":"qwen3_tts","label":"Qwen3-TTS","available":true}],"live":{"status":"ok","loaded":true,"engine":"qwen3_tts","model":"Qwen3-TTS-12Hz-0.6B-Base","speakers":["my_voice"]}}""",
                    )
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        server.start()
        try {
            val vm = ConsoleViewModel(repository = createRepo(server), scope = this)

            suspend fun waitNotLoading() {
                advanceUntilIdle()
                val deadline = System.currentTimeMillis() + 3000
                while (vm.state.value.loading && System.currentTimeMillis() < deadline) {
                    Thread.sleep(20)
                    advanceUntilIdle()
                }
            }

            vm.loadTab(ConsoleTab.ANALYTICS)
            waitNotLoading()
            assertEquals(21, vm.state.value.analytics?.realtime?.todayChatRuns)

            vm.loadTab(ConsoleTab.USERS)
            waitNotLoading()
            assertEquals("AdminPass#1", vm.state.value.users.firstOrNull()?.password)

            vm.loadTab(ConsoleTab.ROLES)
            waitNotLoading()
            assertEquals("admin", vm.state.value.roles.firstOrNull()?.code)
            assertEquals("console:access", vm.state.value.permissions.firstOrNull()?.code)

            vm.loadTab(ConsoleTab.PROMPTS)
            waitNotLoading()
            assertEquals("你是智能助手", vm.state.value.promptDrafts["chat_system"])
            vm.updatePromptDraft("chat_system", "新草稿")
            assertEquals("新草稿", vm.state.value.promptDrafts["chat_system"])

            vm.loadTab(ConsoleTab.MAIL)
            waitNotLoading()
            assertEquals("SmtpCode#9", vm.state.value.mailAccounts.firstOrNull()?.password)

            vm.loadTab(ConsoleTab.ANNOUNCEMENTS)
            waitNotLoading()
            assertEquals("公告1", vm.state.value.announcements.firstOrNull()?.title)

            vm.loadTab(ConsoleTab.TTS)
            waitNotLoading()
            assertNotNull(vm.state.value.ttsEngines)
            assertEquals("qwen3_tts", vm.state.value.ttsEngines?.activeEngine)
            vm.stopTtsPolling()
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `loadTab surfaces HTTP 403 error message and resets loading flag`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            server.enqueue(MockResponse().setResponseCode(403).setBody("""{"detail":"forbidden"}"""))
            val vm = ConsoleViewModel(repository = createRepo(server), scope = this)

            vm.loadTab(ConsoleTab.APIS)
            advanceUntilIdle()
            val deadline = System.currentTimeMillis() + 3000
            while ((vm.state.value.loading || vm.state.value.action.errorMessage == null) && System.currentTimeMillis() < deadline) {
                Thread.sleep(20)
                advanceUntilIdle()
            }

            assertFalse(vm.state.value.loading)
            assertTrue(vm.state.value.action.errorMessage.orEmpty().contains("403"))
        } finally {
            server.shutdown()
        }
    }
}
