package com.agentreact.android.ui.knowledge

import android.net.Uri
import com.agentreact.android.core.media.DeviceMediaRepository
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.KnowledgeDocumentItem
import com.agentreact.android.core.network.KnowledgeRetrievalConfig
import com.agentreact.android.core.network.RetrievedChunkItem
import com.agentreact.android.data.repository.KnowledgeRepository
import com.agentreact.android.ui.theme.AsyncActionState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

enum class KbDetailTab(val label: String) {
    DOCUMENTS("文档列表"),
    CONFIG("切块与检索"),
    RETRIEVE("召回测试"),
}

sealed interface KnowledgeDialogState {
    data object None : KnowledgeDialogState
    data object CreateKb : KnowledgeDialogState
    data class EditKb(val kb: KnowledgeBaseItem) : KnowledgeDialogState
    data class DeleteKb(val kb: KnowledgeBaseItem) : KnowledgeDialogState
    data class DeleteDoc(val doc: KnowledgeDocumentItem) : KnowledgeDialogState
}

data class KnowledgeUiState(
    val selectedKbId: String? = null,
    val detailTab: KbDetailTab = KbDetailTab.DOCUMENTS,
    val action: AsyncActionState = AsyncActionState(),
    val dialog: KnowledgeDialogState = KnowledgeDialogState.None,
    val retrieveQuery: String = "",
    val retrieving: Boolean = false,
    val retrievedChunks: List<RetrievedChunkItem> = emptyList(),
)

/**
 * 知识库管理状态机与用例编排器：
 * - 统一收口知识库 CRUD、文档批量上传入库、切块检索配置保存、召回预览与类型互斥弹窗状态。
 */
class KnowledgeViewModel(
    private val knowledgeRepository: KnowledgeRepository,
    private val mediaRepository: DeviceMediaRepository,
    private val scope: CoroutineScope,
    private val onRefreshCatalog: () -> Unit,
) {
    private val _state = MutableStateFlow(KnowledgeUiState())
    val state: StateFlow<KnowledgeUiState> = _state.asStateFlow()

    fun selectKb(kbId: String?) {
        _state.update {
            it.copy(
                selectedKbId = kbId,
                detailTab = KbDetailTab.DOCUMENTS,
                retrievedChunks = emptyList(),
            )
        }
    }

    fun selectDetailTab(tab: KbDetailTab) {
        _state.update { it.copy(detailTab = tab) }
    }

    fun openDialog(dialog: KnowledgeDialogState) {
        _state.update { it.copy(dialog = dialog) }
    }

    fun dismissDialog() {
        _state.update { it.copy(dialog = KnowledgeDialogState.None) }
    }

    fun dismissNotice() {
        _state.update { it.copy(action = it.action.copy(transientNotice = null)) }
    }

    fun dismissError() {
        _state.update { it.copy(action = it.action.copy(errorMessage = null)) }
    }

    fun updateRetrieveQuery(query: String) {
        _state.update { it.copy(retrieveQuery = query) }
    }

    fun clearAll() {
        _state.value = KnowledgeUiState()
    }

    fun uploadDocuments(kbId: String, uris: List<Uri>) {
        if (uris.isEmpty()) return
        scope.launch {
            _state.update { it.copy(action = it.action.copy(busy = true, errorMessage = null)) }
            var uploadedCount = 0
            var failedCount = 0
            var lastError: String? = null
            for (uri in uris) {
                runCatching {
                    val file = mediaRepository.readUploadFile(uri)
                    knowledgeRepository.uploadAndIngestDocument(
                        kbId = kbId,
                        fileName = file.fileName,
                        mimeType = file.mimeType,
                        bytes = file.bytes,
                    )
                    uploadedCount += 1
                }.onFailure { err ->
                    failedCount += 1
                    lastError = err.message ?: "上传文档失败"
                }
            }
            _state.update { current ->
                val nextError = when {
                    uploadedCount > 0 && failedCount > 0 -> "已上传 $uploadedCount 份文档，另有 $failedCount 份失败"
                    failedCount > 0 -> lastError
                    else -> null
                }
                val nextNotice = if (uploadedCount > 0 && failedCount == 0) {
                    "已上传 $uploadedCount 份文档，后台入库中"
                } else {
                    current.action.transientNotice
                }
                current.copy(
                    action = current.action.copy(
                        busy = false,
                        transientNotice = nextNotice,
                        errorMessage = nextError,
                    ),
                )
            }
            if (uploadedCount > 0) {
                onRefreshCatalog()
            }
        }
    }

    fun saveKnowledgeBase(editing: KnowledgeBaseItem?, name: String, description: String) {
        val trimmedName = name.trim()
        val trimmedDesc = description.trim()
        if (trimmedName.isEmpty()) return
        dismissDialog()
        scope.launch {
            _state.update { it.copy(action = it.action.copy(busy = true, errorMessage = null)) }
            runCatching {
                if (editing == null) {
                    knowledgeRepository.createKnowledgeBase(name = trimmedName, description = trimmedDesc)
                } else {
                    knowledgeRepository.updateKnowledgeBase(
                        kbId = editing.kbId,
                        name = trimmedName,
                        description = trimmedDesc,
                    )
                }
            }.onSuccess {
                _state.update { it.copy(action = it.action.copy(busy = false)) }
                onRefreshCatalog()
            }.onFailure { err ->
                _state.update {
                    it.copy(action = it.action.copy(busy = false, errorMessage = err.message ?: "保存知识库失败"))
                }
            }
        }
    }

    fun deleteKnowledgeBase(target: KnowledgeBaseItem) {
        dismissDialog()
        scope.launch {
            _state.update { it.copy(action = it.action.copy(busy = true, errorMessage = null)) }
            runCatching { knowledgeRepository.deleteKnowledgeBase(target.kbId) }
                .onSuccess {
                    _state.update { current ->
                        current.copy(
                            selectedKbId = if (current.selectedKbId == target.kbId) null else current.selectedKbId,
                            action = current.action.copy(busy = false),
                        )
                    }
                    onRefreshCatalog()
                }
                .onFailure { err ->
                    _state.update {
                        it.copy(action = it.action.copy(busy = false, errorMessage = err.message ?: "删除知识库失败"))
                    }
                }
        }
    }

    fun toggleDocument(docId: String, enabled: Boolean) {
        scope.launch {
            _state.update { it.copy(action = it.action.copy(busy = true, errorMessage = null)) }
            runCatching { knowledgeRepository.toggleDocument(docId, enabled) }
                .onSuccess {
                    _state.update { it.copy(action = it.action.copy(busy = false)) }
                    onRefreshCatalog()
                }
                .onFailure { err ->
                    _state.update {
                        it.copy(action = it.action.copy(busy = false, errorMessage = err.message ?: "切换文档状态失败"))
                    }
                }
        }
    }

    fun ingestOrRetryDocument(doc: KnowledgeDocumentItem) {
        scope.launch {
            _state.update { it.copy(action = it.action.copy(busy = true, errorMessage = null)) }
            runCatching {
                if (doc.status == "uploaded") {
                    knowledgeRepository.ingestDocument(doc.docId)
                } else {
                    knowledgeRepository.retryDocument(doc.docId)
                }
            }.onSuccess {
                _state.update {
                    it.copy(
                        action = it.action.copy(
                            busy = false,
                            transientNotice = "已提交「${doc.name}」后台入库",
                        ),
                    )
                }
                onRefreshCatalog()
            }.onFailure { err ->
                _state.update {
                    it.copy(action = it.action.copy(busy = false, errorMessage = err.message ?: "入库请求失败"))
                }
            }
        }
    }

    fun deleteDocument(target: KnowledgeDocumentItem) {
        dismissDialog()
        scope.launch {
            _state.update { it.copy(action = it.action.copy(busy = true, errorMessage = null)) }
            runCatching { knowledgeRepository.deleteDocument(target.docId) }
                .onSuccess {
                    _state.update { it.copy(action = it.action.copy(busy = false)) }
                    onRefreshCatalog()
                }
                .onFailure { err ->
                    _state.update {
                        it.copy(action = it.action.copy(busy = false, errorMessage = err.message ?: "删除文档失败"))
                    }
                }
        }
    }

    fun saveConfig(kbId: String, config: KnowledgeRetrievalConfig) {
        scope.launch {
            _state.update { it.copy(action = it.action.copy(busy = true, errorMessage = null)) }
            runCatching { knowledgeRepository.updateKnowledgeConfig(kbId, config) }
                .onSuccess {
                    _state.update { it.copy(action = it.action.copy(busy = false)) }
                    onRefreshCatalog()
                }
                .onFailure { err ->
                    _state.update {
                        it.copy(action = it.action.copy(busy = false, errorMessage = err.message ?: "保存切块与检索配置失败"))
                    }
                }
        }
    }

    fun runRetrievePreview(kbId: String) {
        val query = _state.value.retrieveQuery.trim()
        if (query.isEmpty() || _state.value.retrieving) return
        scope.launch {
            _state.update { it.copy(retrieving = true, action = it.action.copy(errorMessage = null)) }
            runCatching {
                knowledgeRepository.retrievePreview(query = query, kbIds = listOf(kbId))
            }.onSuccess { list ->
                _state.update {
                    it.copy(
                        retrieving = false,
                        retrievedChunks = list,
                        action = it.action.copy(
                            transientNotice = if (list.isEmpty()) "未召回相关片段" else it.action.transientNotice,
                        ),
                    )
                }
            }.onFailure { err ->
                _state.update {
                    it.copy(
                        retrieving = false,
                        action = it.action.copy(errorMessage = err.message ?: "召回测试失败"),
                    )
                }
            }
        }
    }
}
