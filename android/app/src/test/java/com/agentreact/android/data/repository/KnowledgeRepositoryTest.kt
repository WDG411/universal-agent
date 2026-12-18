package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.KnowledgeRetrievalConfig
import com.agentreact.android.core.network.SecretTransportManager
import java.io.IOException
import java.util.concurrent.TimeUnit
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
import org.junit.Assert.fail
import org.junit.Test

class KnowledgeRepositoryTest {
    private fun createRepo(server: MockWebServer): KnowledgeRepository {
        val client = OkHttpClient.Builder()
            .connectTimeout(2, TimeUnit.SECONDS)
            .readTimeout(2, TimeUnit.SECONDS)
            .writeTimeout(2, TimeUnit.SECONDS)
            .build()
        val transport = AuthorizedHttpTransport(
            baseUrlProvider = { server.url("/").toString().trimEnd('/') },
            tokenProvider = { "kb-access-token" },
            refreshTokenProvider = { "" },
            onTokensRefreshed = { _, _ -> },
            httpClient = client,
            streamClient = client,
        )
        return KnowledgeRepository(transport)
    }

    @Test
    fun `fetchKnowledgeStatus and listKnowledgeBases decode backend contract`() = runTest {
        val server = MockWebServer()
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "application/json")
                .setBody("""{"enabled":false}"""),
        )
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "application/json")
                .setBody(
                    """[
                        {
                            "id":"kb-1",
                            "name":"开发手册",
                            "description":"内部规范",
                            "config":{"top_k":5,"hybrid_bm25":true,"query_strategy":"multi_query"},
                            "documents":[
                                {"id":"d-1","file_name":"guide.md","status":"ready","enabled":true,"parent_chunks":2,"child_chunks":6},
                                {"id":"d-2","file_name":"draft.pdf","status":"uploaded","enabled":true}
                            ]
                        }
                    ]""",
                ),
        )
        server.start()
        try {
            val repo = createRepo(server)
            assertFalse(repo.fetchKnowledgeStatus().enabled)
            val statusReq = server.takeRequest(2, TimeUnit.SECONDS)
            assertEquals("/api/knowledge/status", statusReq?.path)

            val bases = repo.listKnowledgeBases()
            assertEquals(1, bases.size)
            assertEquals("kb-1", bases[0].kbId)
            assertEquals(1, bases[0].readyDocCount)
            assertEquals(5, bases[0].config.topK)
            assertEquals("multi_query", bases[0].config.queryStrategy)
            assertEquals("d-2", bases[0].documents[1].docId)
            assertEquals("uploaded", bases[0].documents[1].status)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `create update config delete and document routes encode paths and trim inputs`() = runTest {
        val server = MockWebServer()
        val kbBody = """{"kb_id":"kb-1","name":"新名称","description":"说明","config":{"top_k":6},"documents":[]}"""
        server.enqueue(MockResponse().setResponseCode(201).setHeader("Content-Type", "application/json").setBody(kbBody))
        server.enqueue(MockResponse().setResponseCode(200).setHeader("Content-Type", "application/json").setBody(kbBody))
        server.enqueue(MockResponse().setResponseCode(200).setHeader("Content-Type", "application/json").setBody(kbBody))
        server.enqueue(MockResponse().setResponseCode(200).setHeader("Content-Type", "application/json").setBody("""{"ok":true,"deleted":true}"""))
        server.enqueue(MockResponse().setResponseCode(200).setHeader("Content-Type", "application/json").setBody("""{"ok":true,"deleted":true}"""))
        server.start()
        try {
            val repo = createRepo(server)
            val created = repo.createKnowledgeBase(name = "  新名称  ", description = " 说明 ", embeddingModel = " emb-1 ")
            assertEquals("kb-1", created.kbId)
            val req1 = server.takeRequest(2, TimeUnit.SECONDS)
            assertEquals("/api/knowledge/bases", req1?.path)
            assertTrue(req1?.body?.readUtf8().orEmpty().contains(""""name":"新名称""""))

            repo.updateKnowledgeBase(kbId = "kb-1", name = " 改名 ", description = " 新描述 ")
            val req2 = server.takeRequest(2, TimeUnit.SECONDS)
            assertEquals("/api/knowledge/update", req2?.path)

            repo.updateKnowledgeConfig(kbId = "kb-1", config = KnowledgeRetrievalConfig(topK = 6, hybridBm25 = false))
            val req3 = server.takeRequest(2, TimeUnit.SECONDS)
            assertEquals("/api/knowledge/update-config", req3?.path)
            assertTrue(req3?.body?.readUtf8().orEmpty().contains(""""top_k":6"""))

            val delKb = repo.deleteKnowledgeBase("kb with space")
            assertTrue(delKb.deleted)
            val req4 = server.takeRequest(2, TimeUnit.SECONDS)
            assertEquals("DELETE", req4?.method)
            assertEquals("/api/knowledge/bases/kb%20with%20space", req4?.path)

            val delDoc = repo.deleteDocument("  doc-9  ")
            assertTrue(delDoc.deleted)
            val req5 = server.takeRequest(2, TimeUnit.SECONDS)
            assertEquals("/api/knowledge/document-delete", req5?.path)
            assertEquals("""{"doc_id":"doc-9"}""", req5?.body?.readUtf8())
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `uploadDocument sends multipart kb_id and raw file bytes without auto ingest`() = runTest {
        val server = MockWebServer()
        server.enqueue(
            MockResponse()
                .setResponseCode(201)
                .setHeader("Content-Type", "application/json")
                .setBody("""{"doc_id":"d-10","name":"spec.docx","file_type":"docx","size_bytes":12,"status":"uploaded","enabled":true}"""),
        )
        server.start()
        try {
            val repo = createRepo(server)
            val doc = repo.uploadDocument(
                kbId = "kb-7",
                fileName = "spec.docx",
                mimeType = "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                bytes = "PK_DOCX_DATA".toByteArray(),
            )
            assertEquals("d-10", doc.docId)
            assertEquals("uploaded", doc.status)
            assertEquals(1, server.requestCount)

            val req = server.takeRequest(2, TimeUnit.SECONDS)
            assertEquals("POST", req?.method)
            assertEquals("/api/knowledge/document-upload", req?.path)
            val raw = req?.body?.readUtf8().orEmpty()
            assertTrue(raw.contains("""name="kb_id""""))
            assertTrue(raw.contains("kb-7"))
            assertTrue(raw.contains("""filename="spec.docx""""))
            assertTrue(raw.contains("PK_DOCX_DATA"))
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `uploadAndIngestDocument propagates ingest errors instead of swallowing them and skips duplicate ingest`() = runTest {
        val server = MockWebServer()
        // Case 1: upload returns uploaded, ingest fails with 409 -> MUST throw, not return uploaded silently
        server.enqueue(
            MockResponse()
                .setResponseCode(201)
                .setHeader("Content-Type", "application/json")
                .setBody("""{"doc_id":"d-20","name":"a.md","status":"uploaded"}"""),
        )
        server.enqueue(
            MockResponse()
                .setResponseCode(409)
                .setHeader("Content-Type", "application/json")
                .setBody("""{"detail":"文档正在入库处理中"}"""),
        )
        // Case 2: if upload somehow already returned processing, do NOT send a second ingest request
        server.enqueue(
            MockResponse()
                .setResponseCode(201)
                .setHeader("Content-Type", "application/json")
                .setBody("""{"doc_id":"d-21","name":"b.md","status":"processing"}"""),
        )
        server.start()
        try {
            val repo = createRepo(server)
            try {
                repo.uploadAndIngestDocument("kb-1", "a.md", "text/markdown", "hello".toByteArray())
                fail("Expected ingest 409 error to propagate")
            } catch (err: IOException) {
                assertTrue(err.message.orEmpty().contains("409"))
            }
            assertEquals(2, server.requestCount)

            val alreadyProcessing = repo.uploadAndIngestDocument("kb-1", "b.md", "text/markdown", "hi".toByteArray())
            assertEquals("processing", alreadyProcessing.status)
            assertEquals(3, server.requestCount)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun `getKnowledgeSettings attaches X-Client-Pubkey, decrypts SEC-02 mineru_token, and retrievePreview trims query`() = runTest {
        val server = MockWebServer()
        var lastSettingsPubkey: String? = "unset"
        var lastRetrieveBody: String? = null
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                return when (request.path) {
                    "/api/knowledge/settings" -> {
                        val pubkey = request.getHeader(SecretTransportManager.HEADER_CLIENT_PUBKEY)
                        lastSettingsPubkey = pubkey
                        val body = if (pubkey != null) {
                            val sealed = SecretTransportManager.sealEnvelopeWithSpki(pubkey, "mineru-live-token-2026")
                            """{"has_mineru_token":true,"mineru_token":"$sealed"}"""
                        } else {
                            """{"has_mineru_token":true,"mineru_token":null}"""
                        }
                        MockResponse()
                            .setResponseCode(200)
                            .setHeader("Content-Type", "application/json")
                            .setBody(body)
                    }
                    "/api/knowledge/retrieve" -> {
                        lastRetrieveBody = request.body.readUtf8()
                        MockResponse()
                            .setResponseCode(200)
                            .setHeader("Content-Type", "application/json")
                            .setBody("""[{"parent_id":"p-1","kb_id":"kb-1","doc_id":"d-1","file_name":"a.md","section_path":["一"],"content":"命中","score":0.88}]""")
                    }
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        server.start()
        try {
            val repo = createRepo(server)
            val withoutSecret = repo.getKnowledgeSettings(includeSecret = false)
            assertNull(lastSettingsPubkey)
            assertTrue(withoutSecret.hasMineruToken)
            assertNull(withoutSecret.mineruToken)

            val withSecret = repo.getKnowledgeSettings(includeSecret = true)
            assertNotNull(lastSettingsPubkey)
            assertEquals("mineru-live-token-2026", withSecret.mineruToken)

            val hits = repo.retrievePreview("  混合检索  ", listOf("kb-1"), topK = 5)
            assertEquals(1, hits.size)
            assertEquals("a.md", hits[0].fileName)
            assertEquals(listOf("一"), hits[0].sectionPath)
            assertTrue(lastRetrieveBody.orEmpty().contains(""""query":"混合检索""""))
            assertTrue(lastRetrieveBody.orEmpty().contains(""""top_k":5"""))
        } finally {
            server.shutdown()
        }
    }
}
