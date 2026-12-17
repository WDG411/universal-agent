package com.agentreact.android.ui.models

import com.agentreact.android.core.network.ModelConsoleResponse
import com.agentreact.android.core.network.ModelCreateRequest
import com.agentreact.android.core.network.ModelUpdateRequest
import com.agentreact.android.core.network.ModelViewItem
import com.agentreact.android.core.network.PlatformViewItem
import com.agentreact.android.core.network.RoleViewItem
import com.agentreact.android.data.repository.ModelConsoleRepository
import com.agentreact.android.ui.theme.AsyncActionState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

enum class ModelConsoleTab(val label: String) {
    ROLES("默认职责"),
    MODELS("模型列表"),
    PLATFORMS("模型平台"),
}

sealed interface ModelsDialogState {
    data object None : ModelsDialogState
    data class EditRole(val role: RoleViewItem) : ModelsDialogState
    data object CreatePlatform : ModelsDialogState
    data class EditPlatform(val platform: PlatformViewItem) : ModelsDialogState
    data class DeletePlatform(val platform: PlatformViewItem) : ModelsDialogState
    data object CreateModel : ModelsDialogState
    data class EditModel(val model: ModelViewItem) : ModelsDialogState
    data class DeleteModel(val model: ModelViewItem) : ModelsDialogState
}

data class ModelsUiState(
    val activeTab: ModelConsoleTab = ModelConsoleTab.ROLES,
    val console: ModelConsoleResponse? = null,
    val loading: Boolean = true,
    val action: AsyncActionState = AsyncActionState(),
    val dialog: ModelsDialogState = ModelsDialogState.None,
)

/**
 * 模型控制台状态管理器：
 * - 统一收口平台/模型/默认职责 CRUD、百炼目录同步与类型互斥弹窗状态。
 */
class ModelsViewModel(
    private val repository: ModelConsoleRepository,
    private val scope: CoroutineScope,
    private val onCatalogMutated: () -> Unit,
) {
    private val _state = MutableStateFlow(ModelsUiState())
    val state: StateFlow<ModelsUiState> = _state.asStateFlow()

    fun selectTab(tab: ModelConsoleTab) {
        _state.update { it.copy(activeTab = tab) }
    }

    fun openDialog(dialog: ModelsDialogState) {
        _state.update { it.copy(dialog = dialog) }
    }

    fun dismissDialog() {
        _state.update { it.copy(dialog = ModelsDialogState.None) }
    }

    fun dismissNotice() {
        _state.update { it.copy(action = it.action.copy(transientNotice = null)) }
    }

    fun dismissError() {
        _state.update { it.copy(action = it.action.copy(errorMessage = null)) }
    }

    fun clearAll() {
        _state.value = ModelsUiState()
    }

    fun reload(silent: Boolean = false) {
        scope.launch {
            _state.update {
                it.copy(
                    loading = if (silent) it.loading else true,
                    action = it.action.copy(errorMessage = null),
                )
            }
            runCatching { repository.fetchModelConsoleWithSecrets() }
                .onSuccess { data ->
                    _state.update { it.copy(console = data, loading = false) }
                }
                .onFailure { err ->
                    _state.update {
                        it.copy(
                            loading = false,
                            action = it.action.copy(errorMessage = err.message ?: "加载模型配置失败"),
                        )
                    }
                }
        }
    }

    fun setDefaultRole(role: RoleViewItem, model: ModelViewItem) {
        dismissDialog()
        runMutation(
            errorFallback = "保存默认职责模型失败",
            successNotice = { "已将「${role.label}」设为 ${model.displayName}" },
        ) {
            repository.setDefaultModelRole(role.role, model.id)
        }
    }

    fun toggleModelEnabled(model: ModelViewItem, checked: Boolean) {
        runMutation(
            errorFallback = "更新模型状态失败",
            successNotice = { if (checked) "已启用 ${model.displayName}" else "已停用 ${model.displayName}" },
        ) {
            repository.updateModel(
                ModelUpdateRequest(
                    id = model.id,
                    displayName = model.displayName,
                    upstreamName = model.upstreamName,
                    platformId = model.platformId,
                    kind = model.kind,
                    enabled = checked,
                    temperature = model.temperature,
                    maxTokens = model.maxTokens,
                    disableThinking = model.disableThinking,
                    dimensions = model.dimensions,
                ),
            )
        }
    }

    fun importBailianModels(platformId: String) {
        runMutation(
            errorFallback = "同步百炼模型失败",
            successNotice = { res -> "已同步百炼目录，新增 ${res.addedModels} 个模型" },
        ) {
            repository.importBailianModels(platformId)
        }
    }

    fun testPlatformConnection(platform: PlatformViewItem) {
        scope.launch {
            _state.update {
                it.copy(action = it.action.copy(busy = true, errorMessage = null, transientNotice = null))
            }
            runCatching { repository.testConnection(platformId = platform.id) }
                .onSuccess { res ->
                    if (res.ok) {
                        _state.update {
                            it.copy(
                                action = it.action.copy(
                                    busy = false,
                                    transientNotice = "「${platform.name}」连接正常（HTTP ${res.statusCode}, ${res.latencyMs}ms）",
                                ),
                            )
                        }
                    } else {
                        _state.update {
                            it.copy(
                                action = it.action.copy(
                                    busy = false,
                                    errorMessage = "「${platform.name}」连通性测试失败：${res.detail.ifBlank { "HTTP ${res.statusCode}" }}",
                                ),
                            )
                        }
                    }
                }
                .onFailure { err ->
                    _state.update {
                        it.copy(
                            action = it.action.copy(
                                busy = false,
                                errorMessage = "「${platform.name}」测试连接失败：${err.message ?: "未知错误"}",
                            ),
                        )
                    }
                }
        }
    }

    fun savePlatform(
        editing: PlatformViewItem?,
        name: String,
        provider: String,
        baseUrl: String?,
        apiKey: String?,
        clearKey: Boolean,
    ) {
        runMutation(
            errorFallback = "保存平台失败",
            closeDialogOnSuccess = true,
            successNotice = { if (editing == null) "已新增平台 $name" else "已更新平台 $name" },
        ) {
            if (editing == null) {
                repository.createPlatform(name, provider, baseUrl, apiKey)
            } else {
                repository.updatePlatform(editing.id, name, provider, baseUrl, apiKey, clearKey)
            }
        }
    }

    fun deletePlatform(target: PlatformViewItem) {
        dismissDialog()
        runMutation(
            errorFallback = "删除平台失败",
            successNotice = { "已删除平台 ${target.name}" },
        ) {
            repository.deletePlatform(target.id, force = false)
        }
    }

    fun saveModel(
        editing: ModelViewItem?,
        displayName: String,
        upstreamName: String,
        platformId: String,
        kind: String,
        enabled: Boolean,
        temperature: Float?,
        maxTokens: Int?,
        disableThinking: Boolean,
        dimensions: Int?,
    ) {
        runMutation(
            errorFallback = "保存模型失败",
            closeDialogOnSuccess = true,
            successNotice = { if (editing == null) "已新增模型 $displayName" else "已更新模型 $displayName" },
        ) {
            if (editing == null) {
                repository.createModel(
                    ModelCreateRequest(
                        displayName = displayName,
                        upstreamName = upstreamName,
                        platformId = platformId,
                        kind = kind,
                        enabled = enabled,
                        temperature = if (kind == "chat") temperature else null,
                        maxTokens = if (kind == "chat") maxTokens else null,
                        disableThinking = if (kind == "chat") disableThinking else false,
                        dimensions = if (kind == "embedding") dimensions else null,
                    ),
                )
            } else {
                repository.updateModel(
                    ModelUpdateRequest(
                        id = editing.id,
                        displayName = displayName,
                        upstreamName = upstreamName,
                        platformId = platformId,
                        kind = kind,
                        enabled = enabled,
                        temperature = if (kind == "chat") temperature else null,
                        maxTokens = if (kind == "chat") maxTokens else null,
                        disableThinking = if (kind == "chat") disableThinking else false,
                        dimensions = if (kind == "embedding") dimensions else null,
                    ),
                )
            }
        }
    }

    fun deleteModel(target: ModelViewItem) {
        dismissDialog()
        runMutation(
            errorFallback = "删除模型失败",
            successNotice = { "已删除模型 ${target.displayName}" },
        ) {
            repository.deleteModel(target.id, force = false)
        }
    }

    private fun <T> runMutation(
        errorFallback: String,
        closeDialogOnSuccess: Boolean = false,
        successNotice: (T) -> String? = { null },
        block: suspend () -> T,
    ) {
        scope.launch {
            _state.update { it.copy(action = it.action.copy(busy = true, errorMessage = null)) }
            runCatching { block() }
                .onSuccess { res ->
                    _state.update { current ->
                        current.copy(
                            dialog = if (closeDialogOnSuccess) ModelsDialogState.None else current.dialog,
                            action = current.action.copy(
                                busy = false,
                                transientNotice = successNotice(res),
                            ),
                        )
                    }
                    reload(silent = true)
                    onCatalogMutated()
                }
                .onFailure { err ->
                    _state.update {
                        it.copy(
                            action = it.action.copy(
                                busy = false,
                                errorMessage = err.message ?: errorFallback,
                            ),
                        )
                    }
                }
        }
    }
}
