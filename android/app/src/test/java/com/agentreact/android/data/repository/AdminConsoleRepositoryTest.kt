package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.CreateAnnouncementRequest
import com.agentreact.android.core.network.CreateRoleRequest
import com.agentreact.android.core.network.SecretTransportManager
import com.agentreact.android.core.network.UpdateAnnouncementRequest
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * A6 接缝：AdminConsoleRepository 用户/SEC-02 解密、RBAC 角色权限、API 开关、公告、邮箱池、TTS 引擎与大屏契约测试。
 */
class AdminConsoleRepositoryTest {

    private fun createRepo(server: MockWebServer): AdminConsoleRepository {
        val client = OkHttpClient.Builder()
            .connectTimeout(2, TimeUnit.SECONDS)
            .readTimeout(2, TimeUnit.SECONDS)
            .writeTimeout(2, TimeUnit.SECONDS)
            .build()
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { server.url("/").toString().trimEnd('/') },
            tokenProvider = { "tok_admin" },
            refreshTokenProvider = { "" },
            onTokensRefreshed = { _, _ -> },
            httpClient = client,
            streamClient = client,
        )
        return AdminConsoleRepository(transport)
    }

    @Test
    fun `fetchUsers and fetchMailAccounts send X-Client-Pubkey and decrypt SEC-02 secrets`() = runTest {
        val server = MockWebServer()
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val pubkey = request.getHeader(SecretTransportManager.HEADER_CLIENT_PUBKEY)
                    ?: return MockResponse().setResponseCode(400).setBody("missing X-Client-Pubkey")
                return when (request.path) {
                    "/api/admin/users" -> {
                        val sealedPw = SecretTransportManager.sealEnvelopeWithSpki(pubkey, "UserPass#2026")
                        MockResponse().setResponseCode(200).setBody(
                            """[{"id":1,"username":"admin","display_name":"admin","email":"a@b.com","status":"active","is_active":true,"role":"admin","roles":["admin"],"password":"$sealedPw"}]""",
                        )
                    }
                    "/api/admin/mail-accounts" -> {
                        val sealedSmtp = SecretTransportManager.sealEnvelopeWithSpki(pubkey, "smtp-auth-code-888")
                        MockResponse().setResponseCode(200).setBody(
                            """[{"id":"m1","name":"QQ","smtp_host":"smtp.qq.com","smtp_port":465,"use_tls":true,"username":"u@qq.com","password":"$sealedSmtp","from_email":"u@qq.com","enabled":true,"priority":10}]""",
                        )
                    }
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        server.start()
        try {
            val repo = createRepo(server)
            val users = repo.fetchUsers()
            assertEquals(1, users.size)
            assertEquals("UserPass#2026", users[0].password)

            val mails = repo.fetchMailAccounts()
            assertEquals(1, mails.size)
            assertEquals("smtp-auth-code-888", mails[0].password)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `analytics, roles, apis, announcements, and TTS engine controls hit canonical routes`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = createRepo(server)
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"days":14,"generated_at":"2026-12-18T00:00:00Z","realtime":{"online_users_5m":2,"today_dau":5,"today_chat_runs":12,"today_api_requests":99,"active_sessions":3,"redis_connected":true},"totals":{"total_users":10,"active_users":9,"total_threads":20,"total_runs":50}}""",
                ),
            )
            server.enqueue(
                MockResponse().setResponseCode(201).setBody(
                    """{"code":"auditor","name":"审计员","description":"只读大屏","is_system":false,"permissions":["console:access","console:analytics:read"],"user_count":0}""",
                ),
            )
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"key":"voice_sessions","name":"语音会话","path":"/api/voice/sessions","enabled":false}""",
                ),
            )
            server.enqueue(
                MockResponse().setResponseCode(201).setBody(
                    """{"id":"ann_1","title":"维护公告","content":"今晚维护","level":"info","published":true}""",
                ),
            )
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"id":"ann_1","title":"维护公告2","content":"已更新","level":"warning","published":false}""",
                ),
            )
            server.enqueue(
                MockResponse().setResponseCode(202).setBody(
                    """{"accepted":true,"engine":"qwen3_tts","message":"已触发切换"}""",
                ),
            )
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"accepted":true,"action":"stop","service_active":false,"message":"已停止"}""",
                ),
            )

            val analytics = repo.fetchAnalytics(days = 14, forceRefresh = true)
            assertEquals(14, analytics.days)
            assertEquals(12, analytics.realtime.todayChatRuns)

            val role = repo.createRole(
                CreateRoleRequest(
                    code = "auditor",
                    name = "审计员",
                    description = "只读大屏",
                    permissions = listOf("console:access", "console:analytics:read"),
                ),
            )
            assertEquals("auditor", role.code)

            val api = repo.toggleApi("voice_sessions", false)
            assertEquals("voice_sessions", api.key)

            val ann = repo.createAnnouncement(CreateAnnouncementRequest("维护公告", "今晚维护"))
            assertEquals("ann_1", ann.id)

            val updatedAnn = repo.updateAnnouncement(
                UpdateAnnouncementRequest("ann_1", "维护公告2", "已更新", "warning", false),
            )
            assertEquals("维护公告2", updatedAnn.title)

            val sw = repo.switchTtsEngine("qwen3_tts")
            assertTrue(sw.accepted)

            val pwr = repo.powerTtsEngine("stop")
            assertTrue(pwr.accepted)
            assertEquals("stop", pwr.action)

            assertEquals("/api/console/analytics/overview?days=14&force_refresh=true", server.takeRequest(2, TimeUnit.SECONDS)!!.path)
            assertEquals("/api/console/roles/create", server.takeRequest(2, TimeUnit.SECONDS)!!.path)
            assertEquals("/api/console/apis/toggle", server.takeRequest(2, TimeUnit.SECONDS)!!.path)
            assertEquals("/api/admin/announcements", server.takeRequest(2, TimeUnit.SECONDS)!!.path)
            val patchAnn = server.takeRequest(2, TimeUnit.SECONDS)!!
            assertEquals("PATCH", patchAnn.method)
            assertEquals("/api/admin/announcements/ann_1", patchAnn.path)
            assertEquals("/api/console/tts/switch", server.takeRequest(2, TimeUnit.SECONDS)!!.path)
            assertEquals("/api/console/tts/power", server.takeRequest(2, TimeUnit.SECONDS)!!.path)
        } finally {
            server.shutdown()
        }
    }
}
