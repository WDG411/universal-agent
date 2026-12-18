package com.agentreact.android.core.network.models

import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.KnowledgeDocumentItem
import com.agentreact.android.core.network.KnowledgeRetrievalConfig
import com.agentreact.android.core.network.RetrievedChunkItem
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Contract tests for KnowledgeModels DTO defaults and JsonNames compatibility. */
class KnowledgeModelsTest {
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

    @Test
    fun `KnowledgeRetrievalConfig defaults align with backend top_k=5 and single strategy`() {
        val cfg = KnowledgeRetrievalConfig()
        assertEquals("parent_child_markdown", cfg.chunkStrategy)
        assertEquals(500, cfg.childChunkSize)
        assertEquals(80, cfg.childChunkOverlap)
        assertTrue(cfg.hybridBm25)
        assertFalse(cfg.rerankEnabled)
        assertEquals(5, cfg.topK)
        assertEquals("single", cfg.queryStrategy)

        val raw = json.encodeToString(cfg)
        assertTrue(raw.contains(""""top_k":5"""))
        assertTrue(raw.contains(""""query_strategy":"single""""))
    }

    @Test
    fun `KnowledgeBaseItem and KnowledgeDocumentItem decode backend alias fields`() {
        val kb = json.decodeFromString<KnowledgeBaseItem>(
            """{
                "id":"kb-42",
                "name":"安全文档",
                "config":{"top_k":8,"hybrid_bm25":false,"query_strategy":"multi_query"},
                "documents":[
                    {"id":"d-1","file_name":"sec.md","mime_type":"markdown","status":"ready","enabled":true,"chunk_count":10,"page_count":3},
                    {"id":"d-2","file_name":"wip.pdf","status":"uploaded","enabled":true}
                ]
            }""",
        )
        assertEquals("kb-42", kb.kbId)
        assertEquals(8, kb.config.topK)
        assertFalse(kb.config.hybridBm25)
        assertEquals("multi_query", kb.config.queryStrategy)
        assertEquals(1, kb.readyDocCount)
        assertEquals("sec.md", kb.documents[0].name)
        assertEquals(10, kb.documents[0].childChunks)
        assertEquals(3, kb.documents[0].pagesTotal)

        val chunk = json.decodeFromString<RetrievedChunkItem>(
            """{"parent_id":"p-1","kb_id":"kb-42","doc_id":"d-1","file_name":"sec.md","section_path":["一","1.1"],"content":"正文","score":0.91}""",
        )
        assertEquals("p-1", chunk.parentId)
        assertEquals(listOf("一", "1.1"), chunk.sectionPath)
    }
}
