package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.CreateKnowledgeBaseRequest
import com.agentreact.android.core.network.DeleteDocumentRequest
import com.agentreact.android.core.network.IngestDocumentRequest
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.KnowledgeDocumentItem
import com.agentreact.android.core.network.KnowledgeFeatureStatusResponse
import com.agentreact.android.core.network.KnowledgeRetrievalConfig
import com.agentreact.android.core.network.KnowledgeSettingsResponse
import com.agentreact.android.core.network.OkResponse
import com.agentreact.android.core.network.RetrievePreviewRequest
import com.agentreact.android.core.network.RetrievedChunkItem
import com.agentreact.android.core.network.RetryDocumentRequest
import com.agentreact.android.core.network.ToggleDocumentRequest
import com.agentreact.android.core.network.UpdateKnowledgeBaseRequest
import com.agentreact.android.core.network.UpdateKnowledgeConfigRequest
import com.agentreact.android.core.network.UpdateKnowledgeSettingsRequest
import kotlinx.coroutines.CancellationException
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.MediaType.Companion.toMediaTypeOrNull
import okhttp3.MultipartBody
import okhttp3.RequestBody.Companion.toRequestBody
import java.net.URLEncoder

/**
 * 知识库领域仓储：
 * - 统一对接 Rust 网关 RESTful 知识库路由（`/knowledge/bases`、`/knowledge/bases/{id}`、`/knowledge/bases/{id}/documents`、`/knowledge/settings`）；
 * - 支持 MinerU 密钥 SEC-02 信封解密与安全更新。
 */
class KnowledgeRepository(
    private val transport: AuthorizedHttpTransport,
) {
    private fun encodeSegment(value: String): String =
        URLEncoder.encode(value, Charsets.UTF_8.name()).replace("+", "%20")

    suspend fun fetchKnowledgeStatus(): KnowledgeFeatureStatusResponse =
        transport.getJson("/knowledge/status")

    suspend fun listKnowledgeBases(): List<KnowledgeBaseItem> =
        transport.getJson("/knowledge/bases")

    suspend fun createKnowledgeBase(
        name: String,
        description: String = "",
        embeddingModel: String = "",
    ): KnowledgeBaseItem =
        transport.postJson(
            "/knowledge/bases",
            CreateKnowledgeBaseRequest(
                name = name.trim(),
                description = description.trim(),
                embeddingModel = embeddingModel.trim(),
            ),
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
        transport.deleteJson("/knowledge/bases/${encodeSegment(kbId)}")

    suspend fun listDocuments(kbId: String): List<KnowledgeDocumentItem> =
        transport.getJson("/knowledge/bases/${encodeSegment(kbId)}/documents")

    suspend fun deleteDocumentInBase(kbId: String, docId: String): OkResponse =
        transport.deleteJson("/knowledge/bases/${encodeSegment(kbId)}/documents/${encodeSegment(docId)}")

    suspend fun getKnowledgeSettings(includeSecret: Boolean = false): KnowledgeSettingsResponse {
        val raw = transport.getJson<KnowledgeSettingsResponse>(
            path = "/knowledge/settings",
            withClientPubkey = includeSecret,
        )
        val sealed = raw.mineruToken
        return if (includeSecret && !sealed.isNullOrBlank()) {
            raw.copy(mineruToken = transport.decryptSecretEnvelope(sealed))
        } else {
            raw
        }
    }

    suspend fun updateKnowledgeSettings(
        mineruToken: String? = null,
        clearMineruToken: Boolean = false,
    ): KnowledgeSettingsResponse =
        transport.postJson(
            "/knowledge/settings",
            UpdateKnowledgeSettingsRequest(
                mineruToken = mineruToken?.trim()?.ifBlank { null },
                clearMineruToken = clearMineruToken,
            ),
        )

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
        transport.postJson("/knowledge/document-ingest", IngestDocumentRequest(docId = docId.trim()))

    suspend fun uploadAndIngestDocument(
        kbId: String,
        fileName: String,
        mimeType: String,
        bytes: ByteArray,
    ): KnowledgeDocumentItem {
        val uploaded = uploadDocument(kbId, fileName, mimeType, bytes)
        if (uploaded.status != "uploaded") {
            return uploaded
        }
        return try {
            ingestDocument(uploaded.docId)
        } catch (err: CancellationException) {
            throw err
        }
    }

    suspend fun retryDocument(docId: String): KnowledgeDocumentItem =
        transport.postJson("/knowledge/document-retry", RetryDocumentRequest(docId = docId.trim()))

    suspend fun toggleDocument(docId: String, enabled: Boolean): KnowledgeDocumentItem =
        transport.postJson("/knowledge/document-toggle", ToggleDocumentRequest(docId = docId.trim(), enabled = enabled))

    suspend fun deleteDocument(docId: String): OkResponse =
        transport.postJson("/knowledge/document-delete", DeleteDocumentRequest(docId = docId.trim()))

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
