package com.agentreact.android.ui.knowledge

import android.net.Uri
import com.agentreact.android.core.media.DeviceMediaRepository
import com.agentreact.android.core.media.ResolvedUploadFile
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.KnowledgeDocumentItem
import com.agentreact.android.core.network.KnowledgeRetrievalConfig
import com.agentreact.android.core.network.RetrievedChunkItem
import com.agentreact.android.data.repository.KnowledgeRepository
import com.agentreact.android.ui.theme.AsyncActionState
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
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

internal const val MAX_KB_NAME_LEN = 120
internal const val MAX_KB_DESC_LEN = 500

internal fun validateKnowledgeBaseDraft(name: String, description: String): String? {
    val trimmedName = name.trim()
    val trimmedDesc = description.trim()
    return when {
        trimmedName.isEmpty() -> "知识库名称不能为空"
        trimmedName.length > MAX_KB_NAME_LEN -> "知识库名称不能超过 $MAX_KB_NAME_LEN 个字符"
        trimmedDesc.length > MAX_KB_DESC_LEN -> "知识库描述不能超过 $MAX_KB_DESC_LEN 个字符"
        else -> null
    }
}

internal fun summarizeUploadBatch(
    uploadedCount: Int,
    failedCount: Int,
    lastError: String?,
): Pair<String?, String?> {
    val nextError = when {
        uploadedCount > 0 && failedCount > 0 -> "已上传 $uploadedCount 份文档，另有 $failedCount 份失败"
        failedCount > 0 -> lastError ?: "上传文档失败"
        else -> null
    }
    val nextNotice = if (uploadedCount > 0 && failedCount == 0) {
        "已上传 $uploadedCount 份文档，请点击「开始入库」确认入库"
    } else {
        null
    }
    return nextNotice to nextError
}

internal fun shouldUseInitialIngest(doc: KnowledgeDocumentItem): Boolean = doc.status == "uploaded"

/**
 * 知识库管理状态机与用例编排器：
 * - 严格遵守两步上传入库契约：先上传原始文件（停留在 `uploaded`），用户显式确认后再触发入库；
 * - 统一收口知识库 CRUD、切块检索配置保存、防串帧召回预览与类型互斥弹窗状态。
 */
class KnowledgeViewModel(
    private val knowledgeRepository: KnowledgeRepository,
    private val readUploadFile: suspend (Uri) -> ResolvedUploadFile,
    private val scope: CoroutineScope,
    private val onRefreshCatalog: () -> Unit,
) {
    constructor(
        knowledgeRepository: KnowledgeRepository,
        mediaRepository: DeviceMediaRepository,
        scope: CoroutineScope,
        onRefreshCatalog: () -> Unit,
    ) : this(
        knowledgeRepository = knowledgeRepository,
        readUploadFile = mediaRepository::readUploadFile,
        scope = scope,
        onRefreshCatalog = onRefreshCatalog,
    )

    private val _state = MutableStateFlow(KnowledgeUiState())
    val state: StateFlow<KnowledgeUiState> = _state.asStateFlow()

    private var retrieveJob: Job? = null
    private val retrieveGen = AtomicLong(0L)

    fun selectKb(kbId: String?) {
        retrieveJob?.cancel()
        retrieveJob = null
        retrieveGen.incrementAndGet()
        _state.update {
            it.copy(
                selectedKbId = kbId,
                detailTab = KbDetailTab.DOCUMENTS,
                retrieving = false,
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
        retrieveJob?.cancel()
        retrieveJob = null
        retrieveGen.incrementAndGet()
        _state.value = KnowledgeUiState()
    }

    fun uploadDocuments(kbId: String, uris: List<Uri>) {
        if (uris.isEmpty()) return
        uploadFiles(kbId, uris.map { uri -> suspend { readUploadFile(uri) } })
    }

    internal fun uploadFiles(kbId: String, fileLoaders: List<suspend () -> ResolvedUploadFile>) {
        if (fileLoaders.isEmpty()) return
        scope.launch {
            _state.update { it.copy(action = it.action.copy(busy = true, errorMessage = null)) }
            var uploadedCount = 0
            var failedCount = 0
            var lastError: String? = null
            for (loader in fileLoaders) {
                runCatchingCancellable {
                    val file = loader()
                    knowledgeRepository.uploadDocument(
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
            val (nextNotice, nextError) = summarizeUploadBatch(uploadedCount, failedCount, lastError)
            _state.update { current ->
                current.copy(
                    action = current.action.copy(
                        busy = false,
                        transientNotice = nextNotice ?: current.action.transientNotice,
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
        val validationError = validateKnowledgeBaseDraft(name, description)
        if (validationError != null) {
            _state.update { it.copy(action = it.action.copy(errorMessage = validationError)) }
            return
        }
        val trimmedName = name.trim()
        val trimmedDesc = description.trim()
        dismissDialog()
        scope.launch {
            _state.update { it.copy(action = it.action.copy(busy = true, errorMessage = null)) }
            runCatchingCancellable {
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
            runCatchingCancellable { knowledgeRepository.deleteKnowledgeBase(target.kbId) }
                .onSuccess {
                    if (_state.value.selectedKbId == target.kbId) {
                        retrieveJob?.cancel()
                        retrieveJob = null
                        retrieveGen.incrementAndGet()
                    }
                    _state.update { current ->
                        val removedSelected = current.selectedKbId == target.kbId
                        current.copy(
                            selectedKbId = if (removedSelected) null else current.selectedKbId,
                            retrieving = if (removedSelected) false else current.retrieving,
                            retrievedChunks = if (removedSelected) emptyList() else current.retrievedChunks,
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
            runCatchingCancellable { knowledgeRepository.toggleDocument(docId, enabled) }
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
            runCatchingCancellable {
                if (shouldUseInitialIngest(doc)) {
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
        if (target.status == "processing") {
            _state.update {
                it.copy(action = it.action.copy(errorMessage = "文档正在入库处理中，请等待完成或失败后再删除"))
            }
            return
        }
        dismissDialog()
        scope.launch {
            _state.update { it.copy(action = it.action.copy(busy = true, errorMessage = null)) }
            runCatchingCancellable { knowledgeRepository.deleteDocument(target.docId) }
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
            runCatchingCancellable {
                knowledgeRepository.updateKnowledgeConfig(kbId, clampKnowledgeRetrievalConfig(config))
            }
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

    fun runRetrievePreview(kbId: String, topK: Int? = null) {
        val query = _state.value.retrieveQuery.trim()
        if (query.isEmpty()) return
        retrieveJob?.cancel()
        val gen = retrieveGen.incrementAndGet()
        retrieveJob = scope.launch {
            _state.update { it.copy(retrieving = true, action = it.action.copy(errorMessage = null)) }
            runCatchingCancellable {
                knowledgeRepository.retrievePreview(query = query, kbIds = listOf(kbId), topK = topK)
            }.onSuccess { list ->
                if (retrieveGen.get() != gen) return@launch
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
                if (retrieveGen.get() != gen) return@launch
                _state.update {
                    it.copy(
                        retrieving = false,
                        action = it.action.copy(errorMessage = err.message ?: "召回测试失败"),
                    )
                }
            }
        }
    }

    private inline fun <T> runCatchingCancellable(block: () -> T): Result<T> =
        try {
            Result.success(block())
        } catch (err: CancellationException) {
            throw err
        } catch (err: Throwable) {
            Result.failure(err)
        }
}
