package com.agentreact.android.ui.models

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.ModelConsoleResponse
import com.agentreact.android.core.network.ModelViewItem
import com.agentreact.android.core.network.PlatformViewItem
import com.agentreact.android.core.network.ProviderViewItem
import com.agentreact.android.core.network.RoleViewItem

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ModelsDialogHost(
    dialog: ModelsDialogState,
    console: ModelConsoleResponse?,
    platformMap: Map<String, PlatformViewItem>,
    busy: Boolean,
    onDismiss: () -> Unit,
    onSelectRoleModel: (RoleViewItem, ModelViewItem) -> Unit,
    onSavePlatform: (PlatformViewItem?, String, String, String?, String?, Boolean) -> Unit,
    onDeletePlatform: (PlatformViewItem) -> Unit,
    onSaveModel: (ModelViewItem?, String, String, String, String, Boolean, Float?, Int?, Boolean, Int?) -> Unit,
    onDeleteModel: (ModelViewItem) -> Unit,
) {
    when (dialog) {
        ModelsDialogState.None -> Unit

        is ModelsDialogState.EditRole -> {
            val targetRole = dialog.role
            val candidates = console?.models.orEmpty().filter { it.enabled && it.kind == targetRole.kind }
            val candidateById = remember(candidates) { candidates.associateBy { it.id } }
            val pickerOptions = remember(candidates, platformMap) {
                candidates.map { m ->
                    val platformName = platformMap[m.platformId]?.name.orEmpty()
                    val sub = listOf(platformName, m.upstreamName).filter { it.isNotBlank() }.joinToString(" · ")
                    ModelPickerOption(id = m.id, title = m.displayName, subtitle = sub)
                }
            }
            ModelRolePickerSheet(
                title = "选择「${targetRole.label}」默认模型",
                emptyMessage = "暂无可用的${modelKindLabel(targetRole.kind)}模型，请先在模型列表中启用",
                options = pickerOptions,
                selectedId = targetRole.modelId,
                enabled = !busy,
                onSelect = { id -> candidateById[id]?.let { onSelectRoleModel(targetRole, it) } },
                onDismiss = onDismiss,
            )
        }

        ModelsDialogState.CreatePlatform,
        is ModelsDialogState.EditPlatform,
        -> {
            val editing = (dialog as? ModelsDialogState.EditPlatform)?.platform
            PlatformEditorDialog(
                initial = editing,
                providers = console?.providers.orEmpty(),
                busy = busy,
                onDismiss = onDismiss,
                onSave = { name, provider, baseUrl, apiKey, clearKey ->
                    onSavePlatform(editing, name, provider, baseUrl, apiKey, clearKey)
                },
            )
        }

        ModelsDialogState.CreateModel,
        is ModelsDialogState.EditModel,
        -> {
            val editing = (dialog as? ModelsDialogState.EditModel)?.model
            ModelEditorDialog(
                initial = editing,
                platforms = console?.platforms.orEmpty(),
                providers = console?.providers.orEmpty(),
                busy = busy,
                onDismiss = onDismiss,
                onSave = { displayName, upstreamName, platformId, kind, enabled, temperature, maxTokens, disableThinking, dimensions ->
                    onSaveModel(editing, displayName, upstreamName, platformId, kind, enabled, temperature, maxTokens, disableThinking, dimensions)
                },
            )
        }

        is ModelsDialogState.DeletePlatform -> {
            AlertDialog(
                onDismissRequest = onDismiss,
                title = { Text("删除模型平台") },
                text = { Text("确认删除「${dialog.platform.name}」吗？该操作会同时移除平台下不再被引用的模型。") },
                confirmButton = {
                    TextButton(enabled = !busy, onClick = { onDeletePlatform(dialog.platform) }) {
                        Text("删除", color = MaterialTheme.colorScheme.error)
                    }
                },
                dismissButton = { TextButton(onClick = onDismiss) { Text("取消") } },
            )
        }

        is ModelsDialogState.DeleteModel -> {
            AlertDialog(
                onDismissRequest = onDismiss,
                title = { Text("删除模型") },
                text = { Text("确认删除模型「${dialog.model.displayName}」吗？") },
                confirmButton = {
                    TextButton(enabled = !busy, onClick = { onDeleteModel(dialog.model) }) {
                        Text("删除", color = MaterialTheme.colorScheme.error)
                    }
                },
                dismissButton = { TextButton(onClick = onDismiss) { Text("取消") } },
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PlatformEditorDialog(
    initial: PlatformViewItem?,
    providers: List<ProviderViewItem>,
    busy: Boolean,
    onDismiss: () -> Unit,
    onSave: (name: String, provider: String, baseUrl: String?, apiKey: String?, clearApiKey: Boolean) -> Unit,
) {
    val defaultProvider = initial?.provider ?: providers.firstOrNull()?.name ?: "dashscope"
    var name by remember(initial) { mutableStateOf(initial?.name.orEmpty()) }
    var provider by remember(initial) { mutableStateOf(defaultProvider) }
    var baseUrl by remember(initial) {
        mutableStateOf(
            initial?.baseUrl ?: providers.firstOrNull { it.name == defaultProvider }?.defaultBaseUrl.orEmpty(),
        )
    }
    var apiKey by remember(initial) { mutableStateOf("") }
    var clearKey by remember(initial) { mutableStateOf(false) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (initial == null) "新增模型平台" else "编辑模型平台") },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("平台名称") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Text("服务商类型", style = MaterialTheme.typography.labelMedium)
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    val list = providers.ifEmpty {
                        listOf(
                            ProviderViewItem("dashscope", "百炼"),
                            ProviderViewItem("openai", "OpenAI 兼容"),
                            ProviderViewItem("deepseek", "DeepSeek"),
                            ProviderViewItem("ollama", "Ollama"),
                        )
                    }
                    list.forEach { p ->
                        FilterChip(
                            selected = provider == p.name,
                            onClick = {
                                provider = p.name
                                if (initial == null && p.defaultBaseUrl.isNotBlank()) {
                                    baseUrl = p.defaultBaseUrl
                                }
                            },
                            label = { Text(p.label) },
                        )
                    }
                }
                OutlinedTextField(
                    value = baseUrl,
                    onValueChange = { baseUrl = it },
                    label = { Text("Base URL") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = apiKey,
                    onValueChange = {
                        apiKey = it
                        if (it.isNotBlank()) clearKey = false
                    },
                    label = { Text(if (initial?.hasApiKey == true) "API Key（留空保留现有密钥）" else "API Key") },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    modifier = Modifier.fillMaxWidth(),
                )
                if (initial?.hasApiKey == true) {
                    Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        Text("清除已保存的 API Key", style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
                        Switch(checked = clearKey, onCheckedChange = { clearKey = it; if (it) apiKey = "" })
                    }
                }
            }
        },
        confirmButton = {
            Button(
                enabled = !busy && name.isNotBlank(),
                onClick = { onSave(name, provider, baseUrl, apiKey, clearKey) },
            ) { Text("保存") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("取消") } },
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ModelEditorDialog(
    initial: ModelViewItem?,
    platforms: List<PlatformViewItem>,
    providers: List<ProviderViewItem>,
    busy: Boolean,
    onDismiss: () -> Unit,
    onSave: (
        displayName: String,
        upstreamName: String,
        platformId: String,
        kind: String,
        enabled: Boolean,
        temperature: Float?,
        maxTokens: Int?,
        disableThinking: Boolean,
        dimensions: Int?,
    ) -> Unit,
) {
    var displayName by remember(initial) { mutableStateOf(initial?.displayName.orEmpty()) }
    var upstreamName by remember(initial) { mutableStateOf(initial?.upstreamName.orEmpty()) }
    var platformId by remember(initial, platforms) {
        mutableStateOf(initial?.platformId ?: platforms.firstOrNull()?.id.orEmpty())
    }
    var kind by remember(initial) { mutableStateOf(initial?.kind ?: "chat") }
    var enabled by remember(initial) { mutableStateOf(initial?.enabled ?: true) }
    var temperatureText by remember(initial) { mutableStateOf(initial?.temperature?.toString().orEmpty()) }
    var maxTokensText by remember(initial) { mutableStateOf(initial?.maxTokens?.toString().orEmpty()) }
    var disableThinking by remember(initial) { mutableStateOf(initial?.disableThinking ?: false) }
    var dimensionsText by remember(initial) { mutableStateOf(initial?.dimensions?.toString() ?: "1024") }

    val selectedPlatform = platforms.firstOrNull { it.id == platformId }
    val supportedKinds = providers.firstOrNull { it.name == selectedPlatform?.provider }?.kinds
        ?.takeIf { it.isNotEmpty() }
        ?: listOf("chat", "embedding", "rerank", "asr", "tts", "vision")

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (initial == null) "新增模型" else "编辑模型") },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedTextField(
                    value = displayName,
                    onValueChange = { displayName = it },
                    label = { Text("展示名称") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = upstreamName,
                    onValueChange = { upstreamName = it },
                    label = { Text("上游模型标识（如 qwen-plus）") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Text("所属平台", style = MaterialTheme.typography.labelMedium)
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    platforms.forEach { p ->
                        FilterChip(selected = platformId == p.id, onClick = { platformId = p.id }, label = { Text(p.name) })
                    }
                }
                Text("模型类型", style = MaterialTheme.typography.labelMedium)
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    supportedKinds.forEach { k ->
                        FilterChip(selected = kind == k, onClick = { kind = k }, label = { Text(modelKindLabel(k)) })
                    }
                }
                if (kind == "chat") {
                    OutlinedTextField(
                        value = temperatureText,
                        onValueChange = { temperatureText = it },
                        label = { Text("温度（0~2，留空默认）") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = maxTokensText,
                        onValueChange = { maxTokensText = it },
                        label = { Text("最大输出 Token（留空默认）") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        Text("关闭深度思考", style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
                        Switch(checked = disableThinking, onCheckedChange = { disableThinking = it })
                    }
                } else if (kind == "embedding") {
                    OutlinedTextField(
                        value = dimensionsText,
                        onValueChange = { dimensionsText = it },
                        label = { Text("向量维度（如 1024）") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Text("启用此模型", style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
                    Switch(checked = enabled, onCheckedChange = { enabled = it })
                }
            }
        },
        confirmButton = {
            Button(
                enabled = !busy && displayName.isNotBlank() && upstreamName.isNotBlank() && platformId.isNotBlank(),
                onClick = {
                    onSave(
                        displayName.trim(),
                        upstreamName.trim(),
                        platformId,
                        kind,
                        enabled,
                        temperatureText.trim().toFloatOrNull(),
                        maxTokensText.trim().toIntOrNull(),
                        disableThinking,
                        dimensionsText.trim().toIntOrNull(),
                    )
                },
            ) { Text("保存") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("取消") } },
    )
}
