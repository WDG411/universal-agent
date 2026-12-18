package com.agentreact.android.ui.models

import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.ModelViewItem
import com.agentreact.android.core.network.PlatformViewItem
import com.agentreact.android.core.network.RoleViewItem
import com.agentreact.android.core.network.SecretTransportManager
import com.agentreact.android.data.repository.ModelConsoleRepository
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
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
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * A5 接缝：ModelsViewModel 状态机行为测试（拉取加密平台、设置职责回调、连通测试成功/失败反馈）。
 */
@OptIn(ExperimentalCoroutinesApi::class)
class ModelsViewModelTest {

    private fun createRepo(server: MockWebServer): ModelConsoleRepository {
        val client = OkHttpClient.Builder()
            .connectTimeout(2, TimeUnit.SECONDS)
            .readTimeout(2, TimeUnit.SECONDS)
            .writeTimeout(2, TimeUnit.SECONDS)
            .build()
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { server.url("/").toString().trimEnd('/') },
            tokenProvider = { "tok_models_vm" },
            refreshTokenProvider = { "" },
            onTokensRefreshed = { _, _ -> },
            httpClient = client,
            streamClient = client,
        )
        return ModelConsoleRepository(transport)
    }

    @Test
    fun `reload decrypts platform secrets and populates console state`() = runTest {
        val server = MockWebServer()
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val pub = request.getHeader(SecretTransportManager.HEADER_CLIENT_PUBKEY)
                    ?: return MockResponse().setResponseCode(400)
                val sealed = SecretTransportManager.sealEnvelopeWithSpki(pub, "sk-vm-secret")
                return MockResponse().setResponseCode(200).setBody(
                    """{"can_manage":true,"platforms":[{"id":"p1","name":"DeepSeek","provider":"deepseek","api_key":"$sealed","has_api_key":true}],"models":[{"id":"m1","display_name":"DS-V3","upstream_name":"deepseek-chat","platform_id":"p1","kind":"chat","enabled":true}],"roles":[{"role":"normal","label":"日常对话","kind":"chat","model_id":"m1"}]}""",
                )
            }
        }
        server.start()
        try {
            val vm = ModelsViewModel(
                repository = createRepo(server),
                scope = TestScope(StandardTestDispatcher(testScheduler)),
                onCatalogMutated = {},
            )
            vm.reload()
            advanceUntilIdle()
            // Wait briefly for Dispatchers.IO MockWebServer round-trip to settle
            val deadline = System.currentTimeMillis() + 3000
            while (vm.state.value.loading && System.currentTimeMillis() < deadline) {
                Thread.sleep(20)
                advanceUntilIdle()
            }

            val st = vm.state.value
            assertFalse(st.loading)
            assertNull(st.action.errorMessage)
            assertNotNull(st.console)
            assertEquals("sk-vm-secret", st.console!!.platforms[0].apiKey)
            assertEquals("m1", st.console!!.models[0].id)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `testPlatformConnection surfaces latency on ok and errorMessage on failure`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            server.enqueue(
                MockResponse().setResponseCode(200)
                    .setBody("""{"ok":true,"status_code":200,"latency_ms":95,"detail":"ok"}"""),
            )
            server.enqueue(
                MockResponse().setResponseCode(200)
                    .setBody("""{"ok":false,"status_code":401,"latency_ms":42,"detail":"Invalid API Key"}"""),
            )

            val vm = ModelsViewModel(
                repository = createRepo(server),
                scope = this,
                onCatalogMutated = {},
            )
            val platform = PlatformViewItem(id = "p1", name = "OpenAI", provider = "openai")

            vm.testPlatformConnection(platform)
            advanceUntilIdle()
            val d1 = System.currentTimeMillis() + 3000
            while ((vm.state.value.action.busy || vm.state.value.action.transientNotice == null) && System.currentTimeMillis() < d1) {
                Thread.sleep(20)
                advanceUntilIdle()
            }
            assertTrue(vm.state.value.action.transientNotice.orEmpty().contains("95ms"))
            assertNull(vm.state.value.action.errorMessage)

            vm.testPlatformConnection(platform)
            advanceUntilIdle()
            val d2 = System.currentTimeMillis() + 3000
            while ((vm.state.value.action.busy || vm.state.value.action.errorMessage == null) && System.currentTimeMillis() < d2) {
                Thread.sleep(20)
                advanceUntilIdle()
            }
            assertTrue(vm.state.value.action.errorMessage.orEmpty().contains("Invalid API Key"))
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `setDefaultRole triggers onCatalogMutated and updates transientNotice`() = runTest {
        val server = MockWebServer()
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                return when (request.path) {
                    "/api/models/set-role" -> MockResponse().setResponseCode(200).setBody("""{"ok":true}""")
                    "/api/models/list?include_secrets=true" -> MockResponse().setResponseCode(200)
                        .setBody("""{"can_manage":true,"platforms":[],"models":[],"roles":[]}""")
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        server.start()
        try {
            var mutatedCount = 0
            val vm = ModelsViewModel(
                repository = createRepo(server),
                scope = this,
                onCatalogMutated = { mutatedCount += 1 },
            )
            vm.setDefaultRole(
                RoleViewItem(role = "normal", label = "日常对话"),
                ModelViewItem(id = "m1", displayName = "DS-V3", upstreamName = "deepseek-chat", platformId = "p1"),
            )
            val deadline = System.currentTimeMillis() + 3000
            while (mutatedCount == 0 && System.currentTimeMillis() < deadline) {
                Thread.sleep(20)
                advanceUntilIdle()
            }
            assertEquals(1, mutatedCount)
            assertTrue(vm.state.value.action.transientNotice.orEmpty().contains("DS-V3"))
        } finally {
            server.shutdown()
        }
    }
}
