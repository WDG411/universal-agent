package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.CreateKnowledgeBaseRequest
import com.agentreact.android.core.network.DeleteDocumentRequest
import com.agentreact.android.core.network.DeleteKnowledgeBaseRequest
import com.agentreact.android.core.network.IngestDocumentRequest
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.KnowledgeDocumentItem
import com.agentreact.android.core.network.KnowledgeRetrievalConfig
import com.agentreact.android.core.network.OkResponse
import com.agentreact.android.core.network.RetrievePreviewRequest
import com.agentreact.android.core.network.RetrievedChunkItem
import com.agentreact.android.core.network.RetryDocumentRequest
import com.agentreact.android.core.network.ToggleDocumentRequest
import com.agentreact.android.core.network.UpdateKnowledgeBaseRequest
import com.agentreact.android.core.network.UpdateKnowledgeConfigRequest
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.MediaType.Companion.toMediaTypeOrNull
import okhttp3.MultipartBody
import okhttp3.RequestBody.Companion.toRequestBody

/**
 * 知识库领域仓储：
 * - 统一管理知识库 CRUD、切块与检索配置、文档上传与后台入库编排、重试/启停/删除与召回预览。
 */
class KnowledgeRepository(
    private val transport: AuthorizedHttpTransport,
) {
    suspend fun listKnowledgeBases(): List<KnowledgeBaseItem> =
        transport.getJson("/knowledge/list")

    suspend fun createKnowledgeBase(name: String, description: String = ""): KnowledgeBaseItem =
        transport.postJson(
            "/knowledge/create",
            CreateKnowledgeBaseRequest(name = name.trim(), description = description.trim()),
        )

    suspend fun updateKnowledgeBase(
        kbId: String,
        name: String,
        description: String = "",
    ): KnowledgeBaseItem =
        transport.postJson(
            "/knowledge/update",
            UpdateKnowledgeBaseRequest(kbId = kbId, name = name.trim(), description = description.trim()),
        )

    suspend fun updateKnowledgeConfig(
        kbId: String,
        config: KnowledgeRetrievalConfig,
    ): KnowledgeBaseItem =
        transport.postJson(
            "/knowledge/update-config",
            UpdateKnowledgeConfigRequest(kbId = kbId, config = config),
        )

    suspend fun deleteKnowledgeBase(kbId: String): OkResponse =
        transport.postJson("/knowledge/delete", DeleteKnowledgeBaseRequest(kbId = kbId))

    suspend fun uploadDocument(
        kbId: String,
        fileName: String,
        mimeType: String,
        bytes: ByteArray,
    ): KnowledgeDocumentItem {
        val media = mimeType.toMediaTypeOrNull() ?: "application/octet-stream".toMediaType()
        return transport.postMultipartJson("/knowledge/document-upload") {
            MultipartBody.Builder()
                .setType(MultipartBody.FORM)
                .addFormDataPart("kb_id", kbId)
                .addFormDataPart("file", fileName, bytes.toRequestBody(media))
                .build()
        }
    }

    suspend fun ingestDocument(docId: String): KnowledgeDocumentItem =
        transport.postJson("/knowledge/document-ingest", IngestDocumentRequest(docId = docId))

    /**
     * 上传并立即触发异步入库（入库触发失败不回滚已上传文档，保持与后端异步队列语义一致）。
     */
    suspend fun uploadAndIngestDocument(
        kbId: String,
        fileName: String,
        mimeType: String,
        bytes: ByteArray,
    ): KnowledgeDocumentItem {
        val uploaded = uploadDocument(kbId, fileName, mimeType, bytes)
        return runCatching { ingestDocument(uploaded.docId) }.getOrDefault(uploaded)
    }

    suspend fun retryDocument(docId: String): KnowledgeDocumentItem =
        transport.postJson("/knowledge/document-retry", RetryDocumentRequest(docId = docId))

    suspend fun toggleDocument(docId: String, enabled: Boolean): KnowledgeDocumentItem =
        transport.postJson("/knowledge/document-toggle", ToggleDocumentRequest(docId = docId, enabled = enabled))

    suspend fun deleteDocument(docId: String): OkResponse =
        transport.postJson("/knowledge/document-delete", DeleteDocumentRequest(docId = docId))

    suspend fun retrievePreview(
        query: String,
        kbIds: List<String>,
        topK: Int? = null,
    ): List<RetrievedChunkItem> =
        transport.postJson(
            "/knowledge/retrieve",
            RetrievePreviewRequest(query = query.trim(), kbIds = kbIds, topK = topK),
        )
}
