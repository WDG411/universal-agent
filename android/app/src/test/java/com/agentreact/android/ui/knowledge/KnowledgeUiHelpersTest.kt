package com.agentreact.android.ui.knowledge

import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.KnowledgeDocumentItem
import com.agentreact.android.core.network.KnowledgeRetrievalConfig
import com.agentreact.android.core.network.RetrievedChunkItem
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class KnowledgeUiHelpersTest {
    @Test
    fun `formatDocumentStatusLabel renders all lifecycle states and parsing page progress`() {
        assertEquals("已就绪", formatDocumentStatusLabel(KnowledgeDocumentItem(status = "ready")))
        assertEquals("待入库", formatDocumentStatusLabel(KnowledgeDocumentItem(status = "uploaded")))
        assertEquals("失败", formatDocumentStatusLabel(KnowledgeDocumentItem(status = "failed")))
        assertEquals("排队中", formatDocumentStatusLabel(KnowledgeDocumentItem(status = "processing")))
        assertEquals(
            "索引中",
            formatDocumentStatusLabel(KnowledgeDocumentItem(status = "processing", ingestStage = "indexing")),
        )
        assertEquals(
            "解析中",
            formatDocumentStatusLabel(KnowledgeDocumentItem(status = "processing", ingestStage = "parsing")),
        )
        assertEquals(
            "解析中 3/12",
            formatDocumentStatusLabel(
                KnowledgeDocumentItem(
                    status = "processing",
                    ingestStage = "parsing",
                    pagesDone = 3,
                    pagesTotal = 12,
                ),
            ),
        )
    }

    @Test
    fun `retrievedChunkKey guarantees unique LazyColumn keys even when parentId repeats or is blank`() {
        val dup1 = RetrievedChunkItem(parentId = "p-1", kbId = "kb-1", docId = "d-1")
        val dup2 = RetrievedChunkItem(parentId = "p-1", kbId = "kb-1", docId = "d-1")
        val blank1 = RetrievedChunkItem(parentId = "", kbId = "kb-1", docId = "d-2")
        val blank2 = RetrievedChunkItem(parentId = "", kbId = "kb-1", docId = "d-2")

        assertNotEquals(retrievedChunkKey(0, dup1), retrievedChunkKey(1, dup2))
        assertNotEquals(retrievedChunkKey(0, blank1), retrievedChunkKey(1, blank2))
        assertEquals("kb-1:d-1:p-1:0", retrievedChunkKey(0, dup1))
    }

    @Test
    fun `clampKnowledgeRetrievalConfig enforces chunk size overlap topK and strategy invariants`() {
        val clamped = clampKnowledgeRetrievalConfig(
            KnowledgeRetrievalConfig(
                chunkStrategy = "unknown_mode",
                childChunkSize = 50,
                childChunkOverlap = 999,
                embeddingModel = "  emb-1  ",
                rerankModel = "  rerank-1  ",
                topK = 99,
                queryStrategy = "invalid",
            ),
        )
        assertEquals("parent_child_markdown", clamped.chunkStrategy)
        assertEquals(128, clamped.childChunkSize)
        assertEquals(127, clamped.childChunkOverlap)
        assertEquals("emb-1", clamped.embeddingModel)
        assertEquals("rerank-1", clamped.rerankModel)
        assertEquals(20, clamped.topK)
        assertEquals("single", clamped.queryStrategy)

        val validRecursive = clampKnowledgeRetrievalConfig(
            KnowledgeRetrievalConfig(
                chunkStrategy = "recursive_character",
                childChunkSize = 512,
                childChunkOverlap = 80,
                topK = 0,
                queryStrategy = "multi_query",
            ),
        )
        assertEquals("recursive_character", validRecursive.chunkStrategy)
        assertEquals(80, validRecursive.childChunkOverlap)
        assertEquals(1, validRecursive.topK)
        assertEquals("multi_query", validRecursive.queryStrategy)
    }

    @Test
    fun `knowledge models default topK is 5 and readyDocCount counts only ready enabled docs`() {
        assertEquals(5, KnowledgeRetrievalConfig().topK)
        val kb = KnowledgeBaseItem(
            kbId = "kb-1",
            name = "文档库",
            docCount = 10,
            documents = listOf(
                KnowledgeDocumentItem(docId = "1", status = "ready", enabled = true),
                KnowledgeDocumentItem(docId = "2", status = "ready", enabled = false),
                KnowledgeDocumentItem(docId = "3", status = "uploaded", enabled = true),
                KnowledgeDocumentItem(docId = "4", status = "failed", enabled = true),
            ),
        )
        assertEquals(1, kb.readyDocCount)

        val json = Json { ignoreUnknownKeys = true }
        val decoded = json.decodeFromString<KnowledgeDocumentItem>(
            """{"id":"doc-9","file_name":"设计.docx","mime_type":"docx","chunk_count":8,"page_count":4,"created_at":"2026-12-18T00:00:00Z"}""",
        )
        assertEquals("doc-9", decoded.docId)
        assertEquals("设计.docx", decoded.name)
        assertEquals("docx", decoded.fileType)
        assertEquals(8, decoded.childChunks)
        assertEquals(4, decoded.pagesTotal)
    }

    @Test
    fun `summarizeUploadBatch and shouldUseInitialIngest match two-step upload copy`() {
        val (okNotice, okErr) = summarizeUploadBatch(uploadedCount = 2, failedCount = 0, lastError = null)
        assertEquals("已上传 2 份文档，请点击「开始入库」确认入库", okNotice)
        assertNull(okErr)

        val (partNotice, partErr) = summarizeUploadBatch(uploadedCount = 1, failedCount = 2, lastError = "err")
        assertNull(partNotice)
        assertEquals("已上传 1 份文档，另有 2 份失败", partErr)

        val (failNotice, failErr) = summarizeUploadBatch(uploadedCount = 0, failedCount = 1, lastError = "空文件")
        assertNull(failNotice)
        assertEquals("空文件", failErr)

        assertTrue(shouldUseInitialIngest(KnowledgeDocumentItem(status = "uploaded")))
        assertFalse(shouldUseInitialIngest(KnowledgeDocumentItem(status = "failed")))
    }
}
