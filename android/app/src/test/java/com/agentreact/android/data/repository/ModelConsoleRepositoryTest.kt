package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.ModelCreateRequest
import com.agentreact.android.core.network.SecretTransportManager
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * A5 接缝：ModelConsoleRepository 平台/模型 CRUD、SEC-02 密钥解密回显、未保存平台连通测试与角色绑定契约测试。
 */
class ModelConsoleRepositoryTest {

    private fun createRepo(server: MockWebServer): ModelConsoleRepository {
        val client = OkHttpClient.Builder()
            .connectTimeout(2, TimeUnit.SECONDS)
            .readTimeout(2, TimeUnit.SECONDS)
            .writeTimeout(2, TimeUnit.SECONDS)
            .build()
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { server.url("/").toString().trimEnd('/') },
            tokenProvider = { "tok_models" },
            refreshTokenProvider = { "" },
            onTokensRefreshed = { _, _ -> },
            httpClient = client,
            streamClient = client,
        )
        return ModelConsoleRepository(transport)
    }

    @Test
    fun `fetchModelConsoleWithSecrets sends X-Client-Pubkey and decrypts SEC-02 api_key`() = runTest {
        val server = MockWebServer()
        server.dispatcher = object : okhttp3.mockwebserver.Dispatcher() {
            override fun dispatch(request: okhttp3.mockwebserver.RecordedRequest): MockResponse {
                val pubkey = request.getHeader(SecretTransportManager.HEADER_CLIENT_PUBKEY)
                    ?: return MockResponse().setResponseCode(400).setBody("missing pubkey")
                val sealed = SecretTransportManager.sealEnvelopeWithSpki(pubkey, "sk-live-secret-987654")
                return MockResponse()
                    .setResponseCode(200)
                    .setBody(
                        """{"platforms":[{"id":"p1","name":"DeepSeek","provider":"deepseek","base_url":"https://api.deepseek.com","api_key":"$sealed","has_api_key":true}],"models":[],"roles":[]}""",
                    )
            }
        }
        server.start()
        try {
            val repo = createRepo(server)
            val console = repo.fetchModelConsoleWithSecrets()

            assertEquals(1, console.platforms.size)
            assertEquals("sk-live-secret-987654", console.platforms[0].apiKey)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `updatePlatform omits api_key when unchanged and sends null when clearApiKey is true`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = createRepo(server)
            server.enqueue(MockResponse().setResponseCode(200).setBody("""{"ok":true}"""))
            server.enqueue(MockResponse().setResponseCode(200).setBody("""{"ok":true}"""))

            // Keep existing key (apiKey blank, clearApiKey = false) -> must NOT include api_key field
            repo.updatePlatform(
                id = "p1",
                name = " MyPlatform ",
                provider = "openai",
                baseUrl = "https://api.example.com/v1",
                apiKey = "   ",
                clearApiKey = false,
            )
            // Explicitly clear key (clearApiKey = true) -> must send "api_key":null and "base_url":null
            repo.updatePlatform(
                id = "p1",
                name = "MyPlatform",
                provider = "openai",
                baseUrl = "  ",
                apiKey = null,
                clearApiKey = true,
            )

            val r1 = server.takeRequest(2, TimeUnit.SECONDS)!!
            val b1 = r1.body.readUtf8()
            assertEquals("/api/models/platforms/update", r1.path)
            assertTrue(b1.contains(""""name":"MyPlatform""""))
            assertFalse("unchanged blank api_key must be omitted: $b1", b1.contains(""""api_key""""))

            val r2 = server.takeRequest(2, TimeUnit.SECONDS)!!
            val b2 = r2.body.readUtf8()
            assertTrue("clearApiKey=true must send null: $b2", b2.contains(""""api_key":null"""))
            assertTrue("blank baseUrl must send null: $b2", b2.contains(""""base_url":null"""))
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `testConnection supports unsaved platform without platformId`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = createRepo(server)
            server.enqueue(
                MockResponse().setResponseCode(200)
                    .setBody("""{"ok":true,"status_code":200,"latency_ms":128,"detail":"连接成功"}"""),
            )

            val res = repo.testConnection(
                platformId = null,
                baseUrl = " https://api.openai.com/v1 ",
                apiKey = " sk-unsaved-test ",
            )
            val req = server.takeRequest(2, TimeUnit.SECONDS)!!

            assertEquals("POST", req.method)
            assertEquals("/api/models/test-connection", req.path)
            val body = req.body.readUtf8()
            assertTrue(body.contains(""""base_url":"https://api.openai.com/v1""""))
            assertTrue(body.contains(""""api_key":"sk-unsaved-test""""))
            assertTrue(res.ok)
            assertEquals(128, res.latencyMs)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `createModel, setDefaultModelRole, and importBailianModels hit expected endpoints`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = createRepo(server)
            server.enqueue(MockResponse().setResponseCode(200).setBody("""{"ok":true}"""))
            server.enqueue(MockResponse().setResponseCode(200).setBody("""{"ok":true}"""))
            server.enqueue(
                MockResponse().setResponseCode(200)
                    .setBody("""{"ok":true,"imported":5,"updated":2}"""),
            )

            val createRes = repo.createModel(
                ModelCreateRequest(
                    displayName = "DeepSeek V3",
                    upstreamName = "deepseek-chat",
                    platformId = "p1",
                    kind = "chat",
                ),
            )
            assertTrue(createRes.ok)

            val roleRes = repo.setDefaultModelRole("normal", "m_1")
            assertTrue(roleRes.ok)

            val importRes = repo.importBailianModels("p_bailian")
            assertNotNull(importRes)

            assertEquals("/api/models/create", server.takeRequest(2, TimeUnit.SECONDS)!!.path)
            assertEquals("/api/models/set-role", server.takeRequest(2, TimeUnit.SECONDS)!!.path)
            assertEquals("/api/models/platforms/import-bailian", server.takeRequest(2, TimeUnit.SECONDS)!!.path)
        } finally {
            server.shutdown()
        }
    }
}
