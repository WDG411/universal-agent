@file:OptIn(kotlinx.serialization.ExperimentalSerializationApi::class)

package com.agentreact.android.core.network

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonNames

@Serializable
data class KnowledgeDocumentItem(
    @SerialName("doc_id")
    @JsonNames("id", "doc_id")
    val docId: String = "",
    @JsonNames("file_name", "title", "name")
    val name: String = "",
    @SerialName("size_bytes") val sizeBytes: Long = 0L,
    @SerialName("file_type")
    @JsonNames("mime_type", "file_type")
    val fileType: String = "",
    @SerialName("parent_chunks") val parentChunks: Int = 0,
    @SerialName("child_chunks")
    @JsonNames("chunk_count", "child_chunks")
    val childChunks: Int = 0,
    val status: String = "ready",
    val enabled: Boolean = true,
    @SerialName("error_message") val errorMessage: String? = null,
    @SerialName("ingest_stage") val ingestStage: String? = null,
    @SerialName("pages_done") val pagesDone: Int? = null,
    @SerialName("pages_total")
    @JsonNames("page_count", "pages_total")
    val pagesTotal: Int? = null,
    @SerialName("uploaded_at")
    @JsonNames("created_at", "uploaded_at")
    val uploadedAt: String = "",
)

@Serializable
data class CreateKnowledgeBaseRequest(
    val name: String,
    val description: String = "",
    @SerialName("embedding_model") val embeddingModel: String = "",
)

@Serializable
data class UpdateKnowledgeBaseRequest(
    @SerialName("kb_id") val kbId: String,
    val name: String,
    val description: String = "",
)

@Serializable
data class DeleteKnowledgeBaseRequest(
    @SerialName("kb_id") val kbId: String,
)

@Serializable
data class IngestDocumentRequest(
    @SerialName("doc_id") val docId: String,
)

@Serializable
data class RetryDocumentRequest(
    @SerialName("doc_id") val docId: String,
)

@Serializable
data class ToggleDocumentRequest(
    @SerialName("doc_id") val docId: String,
    val enabled: Boolean,
)

@Serializable
data class DeleteDocumentRequest(
    @SerialName("doc_id") val docId: String,
)

@Serializable
data class RetrievePreviewRequest(
    val query: String,
    @SerialName("kb_ids") val kbIds: List<String>,
    @SerialName("top_k") val topK: Int? = null,
)

@Serializable
data class RetrievedChunkItem(
    @SerialName("parent_id") val parentId: String = "",
    @SerialName("kb_id") val kbId: String = "",
    @SerialName("doc_id") val docId: String = "",
    @SerialName("file_name") val fileName: String = "",
    @SerialName("section_path") val sectionPath: List<String> = emptyList(),
    val content: String = "",
    val score: Double = 0.0,
)

@Serializable
data class KnowledgeRetrievalConfig(
    @SerialName("chunk_strategy") val chunkStrategy: String = "parent_child_markdown",
    @SerialName("child_chunk_size") val childChunkSize: Int = 500,
    @SerialName("child_chunk_overlap") val childChunkOverlap: Int = 50,
    @SerialName("embedding_model") val embeddingModel: String = "",
    @SerialName("hybrid_bm25") val hybridBm25: Boolean = true,
    @SerialName("rerank_enabled") val rerankEnabled: Boolean = true,
    @SerialName("rerank_model") val rerankModel: String = "",
    @SerialName("top_k") val topK: Int = 4,
    @SerialName("query_strategy") val queryStrategy: String = "single",
)

@Serializable
data class UpdateKnowledgeConfigRequest(
    @SerialName("kb_id") val kbId: String,
    val config: KnowledgeRetrievalConfig,
)

@Serializable
data class KnowledgeFeatureStatusResponse(
    val enabled: Boolean = true,
)

@Serializable
data class KnowledgeSettingsResponse(
    @SerialName("has_mineru_token") val hasMineruToken: Boolean = false,
    @SerialName("mineru_token") val mineruToken: String? = null,
    @SerialName("updated_at") val updatedAt: String? = null,
)

@Serializable
data class UpdateKnowledgeSettingsRequest(
    @SerialName("mineru_token") val mineruToken: String? = null,
    @SerialName("clear_mineru_token") val clearMineruToken: Boolean = false,
)

@Serializable
data class KnowledgeBaseItem(
    @SerialName("kb_id")
    @JsonNames("id", "kb_id")
    val kbId: String = "",
    val name: String,
    val description: String = "",
    @SerialName("embedding_model") val embeddingModel: String = "",
    @SerialName("doc_count") val docCount: Int = 0,
    val config: KnowledgeRetrievalConfig = KnowledgeRetrievalConfig(),
    val documents: List<KnowledgeDocumentItem> = emptyList(),
) {
    val readyDocCount: Int
        get() = if (documents.isNotEmpty()) {
            documents.count { it.status == "ready" && it.enabled }
        } else {
            docCount
        }
}
