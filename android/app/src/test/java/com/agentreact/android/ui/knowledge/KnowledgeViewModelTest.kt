package com.agentreact.android.ui.knowledge

import com.agentreact.android.core.media.ResolvedUploadFile
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.KnowledgeDocumentItem
import com.agentreact.android.data.repository.KnowledgeRepository
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class KnowledgeViewModelTest {
    private fun buildVm(
        server: MockWebServer,
        scope: TestScope,
        onRefresh: () -> Unit = {},
    ): KnowledgeViewModel {
        val client = OkHttpClient.Builder()
            .connectTimeout(2, TimeUnit.SECONDS)
            .readTimeout(2, TimeUnit.SECONDS)
            .writeTimeout(2, TimeUnit.SECONDS)
            .build()
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { server.url("/").toString().trimEnd('/') },
            tokenProvider = { "tok" },
            refreshTokenProvider = { "" },
            onTokensRefreshed = { _, _ -> },
            httpClient = client,
            streamClient = client,
        )
        return KnowledgeViewModel(
            knowledgeRepository = KnowledgeRepository(transport),
            readUploadFile = { throw UnsupportedOperationException("unused in JVM test") },
            scope = scope,
            onRefreshCatalog = onRefresh,
        )
    }

    @Test
    fun `uploadFiles follows strict two-step flow without auto ingest and reports partial failure`() = runTest {
        val server = MockWebServer()
        server.enqueue(
            MockResponse()
                .setResponseCode(201)
                .setHeader("Content-Type", "application/json")
                .setBody("""{"doc_id":"d-1","name":"ok.md","status":"uploaded"}"""),
        )
        server.enqueue(
            MockResponse()
                .setResponseCode(422)
                .setHeader("Content-Type", "application/json")
                .setBody("""{"detail":"上传的文档内容不能为空"}"""),
        )
        server.start()
        try {
            var refreshCount = 0
            val vmScope = TestScope(StandardTestDispatcher(testScheduler))
            val vm = buildVm(server, vmScope) { refreshCount += 1 }
            vm.uploadFiles(
                kbId = "kb-1",
                fileLoaders = listOf(
                    { ResolvedUploadFile("ok.md", "text/markdown", "# Title".toByteArray()) },
                    { ResolvedUploadFile("empty.md", "text/markdown", ByteArray(0)) },
                ),
            )
            val deadline = System.currentTimeMillis() + 3000
            vmScope.advanceUntilIdle()
            while ((vm.state.value.action.busy || refreshCount == 0) && System.currentTimeMillis() < deadline) {
                Thread.sleep(20)
                vmScope.advanceUntilIdle()
            }
            // Ensure requests only hit /document-upload and NEVER /document-ingest
            val req1 = server.takeRequest(2, TimeUnit.SECONDS)
            val req2 = server.takeRequest(2, TimeUnit.SECONDS)
            assertEquals("/api/knowledge/document-upload", req1?.path)
            assertEquals("/api/knowledge/document-upload", req2?.path)
            assertEquals(2, server.requestCount)
            assertEquals(1, refreshCount)
            assertFalse(vm.state.value.action.busy)
            assertEquals("已上传 1 份文档，另有 1 份失败", vm.state.value.action.errorMessage)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `saveKnowledgeBase rejects blank or oversized inputs without calling server`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val vm = buildVm(server, TestScope(StandardTestDispatcher(testScheduler)))
            vm.saveKnowledgeBase(null, "   ", "ok")
            assertEquals("知识库名称不能为空", vm.state.value.action.errorMessage)

            vm.saveKnowledgeBase(null, "a".repeat(121), "")
            assertNotNull(vm.state.value.action.errorMessage)
            assertTrue(vm.state.value.action.errorMessage.orEmpty().contains("120"))

            vm.saveKnowledgeBase(null, "正常名称", "d".repeat(501))
            assertTrue(vm.state.value.action.errorMessage.orEmpty().contains("500"))
            assertEquals(0, server.requestCount)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `deleteDocument blocks processing document locally without sending DELETE request`() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val vm = buildVm(server, TestScope(StandardTestDispatcher(testScheduler)))
            vm.deleteDocument(KnowledgeDocumentItem(docId = "d-proc", name = "report.pdf", status = "processing"))
            assertEquals(0, server.requestCount)
            assertTrue(vm.state.value.action.errorMessage.orEmpty().contains("入库处理中"))
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `ingestOrRetryDocument routes uploaded to document-ingest and failed to document-retry`() = runTest {
        val server = MockWebServer()
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "application/json")
                .setBody("""{"doc_id":"d-up","name":"a.md","status":"processing"}"""),
        )
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "application/json")
                .setBody("""{"doc_id":"d-fail","name":"b.pdf","status":"processing"}"""),
        )
        server.start()
        try {
            val vmScope = TestScope(StandardTestDispatcher(testScheduler))
            val vm = buildVm(server, vmScope)

            vm.ingestOrRetryDocument(KnowledgeDocumentItem(docId = "d-up", name = "a.md", status = "uploaded"))
            vmScope.advanceUntilIdle()
            val d1 = System.currentTimeMillis() + 3000
            while ((vm.state.value.action.busy || vm.state.value.action.transientNotice == null) && System.currentTimeMillis() < d1) {
                Thread.sleep(20)
                vmScope.advanceUntilIdle()
            }
            val req1 = server.takeRequest(2, TimeUnit.SECONDS)
            assertEquals("/api/knowledge/document-ingest", req1?.path)
            assertEquals("已提交「a.md」后台入库", vm.state.value.action.transientNotice)

            vm.ingestOrRetryDocument(KnowledgeDocumentItem(docId = "d-fail", name = "b.pdf", status = "failed"))
            vmScope.advanceUntilIdle()
            val d2 = System.currentTimeMillis() + 3000
            while (vm.state.value.action.busy && System.currentTimeMillis() < d2) {
                Thread.sleep(20)
                vmScope.advanceUntilIdle()
            }
            val req2 = server.takeRequest(2, TimeUnit.SECONDS)
            assertEquals("/api/knowledge/document-retry", req2?.path)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `selectKb cancels stale retrieval preview and clears previous chunks`() = runTest {
        val server = MockWebServer()
        server.enqueue(
            MockResponse()
                .setBodyDelay(250, TimeUnit.MILLISECONDS)
                .setResponseCode(200)
                .setHeader("Content-Type", "application/json")
                .setBody("""[{"parent_id":"p-old","kb_id":"kb-old","doc_id":"d-1","file_name":"old.md","content":"stale","score":0.9}]"""),
        )
        server.start()
        try {
            val vmScope = TestScope(StandardTestDispatcher(testScheduler))
            val vm = buildVm(server, vmScope)
            vm.selectKb("kb-old")
            vm.updateRetrieveQuery("安全机制")
            vm.runRetrievePreview("kb-old", topK = 5)
            // Immediately switch to kb-new before kb-old finishes
            vm.selectKb("kb-new")
            vmScope.advanceUntilIdle()

            assertEquals("kb-new", vm.state.value.selectedKbId)
            assertFalse(vm.state.value.retrieving)
            assertTrue(vm.state.value.retrievedChunks.isEmpty())
            assertNull(vm.state.value.action.errorMessage)
        } finally {
            server.shutdown()
        }
    }
}
